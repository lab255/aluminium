//! Kinds for the content views (split view, web view, log view), icons and
//! role surfaces.

use super::{children, pick};
use crate::protocol::{Icon, SurfaceRole};
use crate::tree::composite::{Composite, CompositeSpec, PropSpec, SlotSpec, Value};
use crate::tree::NodeEventKind;
use crate::view::web::{LogHandle, WebViewHandle};
use crate::view::{icon, Column, LogView, Pane, SplitView, Surface, View, WebView};

// --- Split view -----------------------------------------------------------------

pub(crate) static SPLIT_VIEW: CompositeSpec =
    CompositeSpec::new("SplitView", "view::SplitView", |c| {
        let mut split = SplitView::new().on_change(c.emitter_with(NodeEventKind::SplitChanged));
        if c.number("collapseBelow") > 0.0 {
            split = split.collapse_below(c.number("collapseBelow") as f32);
        }
        if let Some(name) = c.opt_text("autosave") {
            split = split.autosave(name);
        }
        // A split view has two or three panes: missing ones are empty,
        // extra ones are not shown.
        let mut panes: Vec<Pane> = c
            .slot("panes")
            .iter()
            .take(3)
            .map(|child| match child.as_kind(&PANE) {
                Some(pane) => self::pane(&pane),
                None => Pane::new(child.view()),
            })
            .collect();
        while panes.len() < 2 {
            panes.push(Pane::new(Column::new()));
        }
        for pane in panes {
            split = split.pane(pane);
        }
        split.into()
    })
    .doc(
        "Side-by-side panes with draggable dividers. Its `panes` slot takes two or \
         three `Pane`s (any other node is a pane with the default size; missing \
         panes are empty, a fourth and later are not shown). Reports `SplitChanged` \
         when the user drags a divider or collapses a pane.",
    )
    .props(&[
        PropSpec::number(
            "collapseBelow",
            0.0,
            "Collapse the first collapsible pane when narrower than this (0 for never).",
        ),
        PropSpec::opt_text("autosave", "A name to save the pane sizes under."),
    ])
    .slots(&[SlotSpec::new("panes", "The panes, leading to trailing.")])
    .events(&["SplitChanged"]);

pub(crate) static PANE: CompositeSpec = CompositeSpec::new("Pane", "view::Pane", |c| {
    // Outside a split view a pane is just its content.
    match c.first("content") {
        Some(child) => child.view(),
        None => Column::new().into(),
    }
})
.doc("One pane of a `SplitView`, read as data by its split view (outside one, just its content).")
.props(&[
    PropSpec::number(
        "size",
        240.0,
        "The initial width (ignored for the last pane).",
    ),
    PropSpec::number("min", 0.0, "The narrowest the user may drag it."),
    PropSpec::number(
        "max",
        0.0,
        "The widest the user may drag it (0 for no limit).",
    ),
    PropSpec::flag("collapsible", false, "Let the user collapse it."),
    PropSpec::flag("collapsed", false, "Start collapsed (implies collapsible)."),
])
.slots(&[SlotSpec::new("content", "The pane's content.")]);

fn pane(c: &Composite) -> Pane {
    // Read as data: its own theme reaches its content this way.
    let content = match c.first("content") {
        Some(child) => c.in_own_theme(move || child.view()),
        None => Column::new().into(),
    };
    let mut pane = Pane::new(content).size(c.number("size") as f32);
    if c.number("max") > 0.0 {
        pane = pane.limits(c.number("min") as f32, c.number("max") as f32);
    } else if c.number("min") > 0.0 {
        pane = pane.limits(c.number("min") as f32, f32::INFINITY);
    }
    if c.flag("collapsed") {
        pane = pane.collapsed();
    } else if c.flag("collapsible") {
        pane = pane.collapsible();
    }
    pane
}

// --- Web view and log view --------------------------------------------------------

pub(crate) static WEB_VIEW: CompositeSpec = CompositeSpec::new("WebView", "view::WebView", |c| {
    let handle = c.keep(WebViewHandle::new);
    {
        let handle = handle.clone();
        c.stream("postMessage", move |message| {
            if let Value::Text(message) = message {
                handle.post_message(message);
            }
        });
    }
    WebView::new(c.text("url"))
        .handle(&handle)
        .on_navigated(c.emitter_with(NodeEventKind::Navigated))
        .on_title_changed(c.emitter_with(NodeEventKind::TitleChanged))
        .on_message(c.emitter_with(NodeEventKind::Message))
        .on_load_failed(c.emitter_with(|f: crate::protocol::WebViewFailure| {
            NodeEventKind::LoadFailed {
                url: f.url,
                reason: f.reason,
                detail: f.detail,
            }
        }))
        .into()
})
.doc(
    "A web page. Reports `Navigated`, `TitleChanged`, `LoadFailed` and \
     `Message` (from the page's script). Each write to `postMessage` sends \
     its text to the page (dropped while the page is not shown, as `WebViewHandle::post_message`).",
)
.props(&[
    PropSpec::text("url", "The page's address."),
    PropSpec::text(
        "postMessage",
        "Each write sends its text to the page, in order.",
    )
    .stream(),
])
.events(&["Navigated", "TitleChanged", "Message", "LoadFailed"]);

pub(crate) static LOG_VIEW: CompositeSpec = CompositeSpec::new("LogView", "view::LogView", |c| {
    // Kept across renders: it holds what was appended before the log was
    // shown, and re-renders keep its widget and lines.
    let handle = c.keep(LogHandle::new);
    {
        let handle = handle.clone();
        c.stream("append", move |text| {
            if let Value::Text(text) = text {
                handle.append(text);
            }
        });
    }
    let mut log = LogView::new(&handle)
        .follow_tail(c.flag("followTail"))
        .wrap(c.flag("wrap"));
    if c.number("maxLines") > 0.0 {
        log = log.max_lines(c.number("maxLines") as u32);
    }
    log.into()
})
.doc(
    "A scrolling, append-only log. Each write to `append` adds its text at the \
     end, including writes made before the log is shown.",
)
.props(&[
    PropSpec::text(
        "append",
        "Each write appends its text, in order (lines end with a newline).",
    )
    .stream(),
    PropSpec::number(
        "maxLines",
        0.0,
        "Drop the oldest lines past this many (0 for no limit).",
    ),
    PropSpec::flag("followTail", true, "Keep the newest line in view."),
    PropSpec::flag(
        "wrap",
        true,
        "Wrap long lines at the view's width, or keep each on one line and scroll sideways. \
         Decided when the log is first shown.",
    ),
]);

// --- Icons and surfaces -----------------------------------------------------------

pub(crate) static ICON: CompositeSpec = CompositeSpec::new("Icon", "view::IconView", |c| {
    let name = c.text("icon");
    let Some(&which) = Icon::ALL.iter().find(|i| i.name() == name) else {
        return Column::new().into();
    };
    let mut view = icon(which);
    if c.number("size") > 0.0 {
        view = view.size(c.number("size") as f32);
    }
    if let Some(color) = c.color("color") {
        view = view.color(color);
    }
    if let Some(label) = c.opt_text("a11yLabel") {
        view = view.a11y_label(label);
    }
    view.into()
})
.doc(
    "A standard icon: the platform's symbol where it has one, else the drawn \
     fallback. Unknown names render nothing.",
)
.props(&[
    PropSpec::text("icon", "The icon's kebab-case name (`chevron-left`)."),
    PropSpec::number(
        "size",
        0.0,
        "The size in points (the body text size when 0).",
    ),
    PropSpec::color("color", "The tint (the label colour when unset)."),
    PropSpec::opt_text("a11yLabel", "The accessible name (decorative when unset)."),
]);

pub(crate) static SURFACE: CompositeSpec = CompositeSpec::new("Surface", "view::Surface", |c| {
    let role = pick(
        c,
        "role",
        &[
            ("Group", SurfaceRole::Group),
            ("Sidebar", SurfaceRole::Sidebar),
            ("Toolbar", SurfaceRole::Toolbar),
            ("Card", SurfaceRole::Card),
            ("Banner", SurfaceRole::Banner),
            ("Popover", SurfaceRole::Popover),
        ],
    );
    View::from(Surface::new().role(role).children(children(c, "children")))
})
.doc(
    "A surface in a role: the platform's own background, border and radius for \
     it, or the theme's.",
)
.props(&[PropSpec::choice(
    "role",
    &["Group", "Sidebar", "Toolbar", "Card", "Banner", "Popover"],
    "Group",
    "What the surface is.",
)])
.slots(&[SlotSpec::new("children", "The surface's content.")]);
