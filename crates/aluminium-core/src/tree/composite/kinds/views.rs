//! Kinds for the content views (split view, web view, log view), icons,
//! surfaces and text.

use super::layout::{ALIGNS, ALIGN_TABLE, JUSTIFIES, JUSTIFY_TABLE};
use super::{
    children, cursor, family, figures, focus_ring_prop, pick, positive, CURSOR, FIGURES,
    FOCUS_RING, FONT_FAMILY, FONT_SIZE, WEB_KEYS,
};
use crate::controls::{gated, CLEAR};
use crate::protocol::{
    FocusRingVisibility, FontWeight, Icon, Prop, SurfaceRole, TextAlign, Truncation,
};
use crate::reactive::{signal, untrack, Signal};
use crate::theme::{use_theme, TextRole};
use crate::tree::composite::{
    Composite, CompositeSpec, PropDefault, PropSpec, PropType, SlotSpec, Value, WIDGET_PROPS,
};
use crate::tree::{EventMask, NodeEventKind};

use crate::view::web::{LogHandle, WebViewHandle};
use crate::view::{
    icon, role_fill, Column, LogView, Pane, SplitDividers, SplitView, Surface, Text, View, WebView,
};
use std::rc::Rc;

// --- Split view -----------------------------------------------------------------

pub(crate) const DIVIDERS: &[&str] = &["Adjustable", "PointerOnly", "Fixed"];

pub(crate) fn dividers(c: &Composite) -> SplitDividers {
    match c.choice("dividers").as_str() {
        "PointerOnly" => SplitDividers::PointerOnly,
        "Fixed" => SplitDividers::Fixed,
        _ => SplitDividers::Adjustable,
    }
}

pub(crate) static SPLIT_VIEW: CompositeSpec =
    CompositeSpec::new("SplitView", "view::SplitView", |c| {
        let mut split = SplitView::new().on_change(c.emitter_with(NodeEventKind::SplitChanged));
        if c.number("collapseBelow") > 0.0 {
            split = split.collapse_below(c.number("collapseBelow") as f32);
        }
        if let Some(name) = c.opt_text("autosave") {
            split = split.autosave(name);
        }
        split = split.dividers(dividers(c));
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
        PropSpec::choice(
            "dividers",
            DIVIDERS,
            "Adjustable",
            "How the user moves the dividers: with the pointer, the keys and assistive \
             technology; without the keys, so that Tab passes; or not at all.",
        ),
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
// Read as data by its split view, so it has no view of its own.
.client_props(&[])
.no_outer_layout()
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
    PropSpec::opt_text(
        "label",
        "What the pane is called: assistive technology hears the divider after it as \
         \"Resize\" and this.",
    ),
])
.slots(&[SlotSpec::one("content", "The pane's content.")]);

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
    if let Some(label) = c.opt_text("label") {
        pane = pane.label(label);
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
        c.streams(&["postMessage", "reload"], move |_, value| match value {
            Value::Text(message) => {
                handle.post_message(message);
            }
            Value::Bool(true) => {
                handle.reload();
            }
            _ => {}
        });
    }
    let mut web = WebView::new(c.text("url"));
    web.download_config().node = Some(c.id());
    let config = web.download_config();
    if let Value::Int(v) = c.value("downloadLive") {
        config.limits.live = v.max(0) as usize;
    }
    if let Value::Int(v) = c.value("downloadLiveInApp") {
        config.limits.live_in_app = v.max(0) as usize;
    }
    if let Value::Int(v) = c.value("downloadPanels") {
        config.limits.panels = usize::try_from(v).ok();
    }
    if let Value::Int(v) = c.value("downloadWithinMs") {
        config.limits.within = std::time::Duration::from_millis(v.max(0) as u64);
    }
    if let Some(v) = c.opt_text("downloadTitle") {
        config.strings.title = v;
    }
    if let Some(v) = c.opt_text("downloadMessage") {
        config.strings.message = v;
    }
    if let Some(v) = c.opt_text("downloadMore") {
        config.strings.more = v;
    }
    if let Some(v) = c.opt_text("downloadPageTitle") {
        config.strings.page_title = v;
    }
    if let Some(v) = c.opt_text("downloadPageMessage") {
        config.strings.page_message = v;
    }
    if let Some(v) = c.opt_text("downloadPageMore") {
        config.strings.page_more = v;
    }
    if let Some(v) = c.opt_text("downloadFileTitle") {
        config.strings.file_title = v;
    }
    if let Some(v) = c.opt_text("downloadFileMessage") {
        config.strings.file_message = v;
    }
    if let Some(v) = c.opt_text("downloadFileMore") {
        config.strings.file_more = v;
    }
    if let Some(v) = c.opt_text("downloadAllow") {
        config.strings.allow = v;
    }
    if let Some(v) = c.opt_text("downloadRefuse") {
        config.strings.refuse = v;
    }

    if let Value::Int(restarts) = c.value("maxRestarts") {
        web = web.max_restarts(restarts.clamp(0, u32::MAX as i64) as u32);
    }
    web = web.keys(pick(c, "keys", WEB_KEYS));
    web.handle(&handle)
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
     its text to the page, and each `true` written to `reload` loads the page \
     again (both dropped while the page is not shown, as `WebViewHandle` does).",
)
.props(&[
    PropSpec::text("url", "The page's address.").required(),
    PropSpec::text(
        "postMessage",
        "Each write sends its text to the page, in order.",
    )
    .stream(),
    PropSpec::flag(
        "reload",
        false,
        "Each write of `true` loads the page again, in order with `postMessage`.",
    )
    .stream(),
    PropSpec::new(
        "maxRestarts",
        PropType::Int,
        PropDefault::Null,
        "How many times in a row the page starts again after its process ended \
         (the platform view's default, 3, when unset).",
    ),
    PropSpec::choice(
        "keys",
        &["AppFirst", "PageFirst"],
        "AppFirst",
        "Who gets a key first that is pressed in the page: the app, whose \
         shortcuts then work there, or the page (`PageFirst`), for one that is an \
         app itself. F6 leaves the page either way. No effect on iPad.",
    ),
    PropSpec::new(
        "downloadLive",
        PropType::Int,
        PropDefault::Null,
        "Download policy.",
    ),
    PropSpec::new(
        "downloadLiveInApp",
        PropType::Int,
        PropDefault::Null,
        "Download policy.",
    ),
    PropSpec::new(
        "downloadPanels",
        PropType::Int,
        PropDefault::Null,
        "Save panels per origin before asking for confirmation. Use `-1` for no panel limit.",
    ),
    PropSpec::new(
        "downloadWithinMs",
        PropType::Int,
        PropDefault::Null,
        "Download policy.",
    ),
    PropSpec::opt_text("downloadTitle", "Download panel wording."),
    PropSpec::opt_text("downloadMessage", "Download panel wording."),
    PropSpec::opt_text("downloadMore", "Download panel wording."),
    PropSpec::opt_text("downloadPageTitle", "Download panel wording."),
    PropSpec::opt_text("downloadPageMessage", "Download panel wording."),
    PropSpec::opt_text("downloadPageMore", "Download panel wording."),
    PropSpec::opt_text("downloadFileTitle", "Download panel wording."),
    PropSpec::opt_text("downloadFileMessage", "Download panel wording."),
    PropSpec::opt_text("downloadFileMore", "Download panel wording."),
    PropSpec::opt_text("downloadAllow", "Download panel wording."),
    PropSpec::opt_text("downloadRefuse", "Download panel wording."),
])
.events(&[
    "Navigated",
    "TitleChanged",
    "Message",
    "LoadFailed",
    "DownloadRequested",
    "DownloadChanged",
    "DownloadsMissed",
])
.record(&["url"]);

pub(crate) static LOG_VIEW: CompositeSpec = CompositeSpec::new("LogView", "view::LogView", |c| {
    // Kept across renders: it holds what was appended before the log was
    // shown, and re-renders keep its widget and lines.
    let handle = c.keep(LogHandle::new);
    {
        let handle = handle.clone();
        c.streams(&["append", "clear"], move |_, value| match value {
            Value::Text(text) => handle.append(text),
            Value::Bool(true) => handle.clear(),
            _ => {}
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
     end, and each `true` written to `clear` empties it, in the order of the \
     writes and including those made before the log is shown.",
)
.props(&[
    PropSpec::text(
        "append",
        "Each write appends its text, in order (lines end with a newline).",
    )
    .stream(),
    PropSpec::flag(
        "clear",
        false,
        "Each write of `true` empties the log, in order with `append`.",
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
    View::from(view).control_of(c.id())
})
.doc(
    "A standard icon: the platform's symbol where it has one, else the drawn \
     fallback. Unknown names render nothing.",
)
.client_props(&["Hidden", "AccessibilityLabel", "AccessibilityIdentifier"])
.props(&[
    PropSpec::text("icon", "The icon's kebab-case name (`chevron-left`).").required(),
    PropSpec::number(
        "size",
        0.0,
        "The size in points (the body text size when 0).",
    ),
    PropSpec::color("color", "The tint (the label colour when unset)."),
    PropSpec::opt_text("a11yLabel", "The accessible name (decorative when unset)."),
]);

const SURFACE_ROLES: &[(&str, Option<SurfaceRole>)] = &[
    ("None", None),
    ("Group", Some(SurfaceRole::Group)),
    ("Sidebar", Some(SurfaceRole::Sidebar)),
    ("Toolbar", Some(SurfaceRole::Toolbar)),
    ("Card", Some(SurfaceRole::Card)),
    ("Banner", Some(SurfaceRole::Banner)),
    ("Popover", Some(SurfaceRole::Popover)),
];

pub(crate) static SURFACE: CompositeSpec = CompositeSpec::new("Surface", "view::Surface", |c| {
    let mut surface = Surface::new()
        .justify(pick(c, "justify", JUSTIFY_TABLE))
        .children(children(c, "children"));
    if let Some(align) = pick(c, "align", ALIGN_TABLE) {
        surface = surface.align(align);
    }
    if let Some(padding) = c.length("padding") {
        surface = surface.padding(padding);
    }
    let role = pick(c, "role", SURFACE_ROLES);
    if let Some(role) = role {
        surface = surface.role(role);
    }
    let ring = pick(c, "focusRing", FOCUS_RING);
    if ring != FocusRingVisibility::Platform {
        surface = surface.focus_ring(ring);
    }
    // A button for a client that listened as it was mounted, as
    // `Surface::on_click` makes one;
    // disabled, it is one that cannot be pressed. A disabled section around
    // it disables it too.
    let button = c.mounted_listening(
        EventMask::INVOKED,
        true,
        "listen before the surface is shown, and switch it off with `enabled`",
    );
    let own = c.bound::<bool>("enabled");
    let enabled = gated(Rc::new(move || own.get()));
    let Hovered(hovered) = c.keep(|| Hovered(signal(false)));
    // After the role, whose look they override.
    let fill = c.bound_color("background");
    match c.bound_color("hoverBackground") {
        Some(over) => {
            let (theme, enabled) = (use_theme(), enabled.clone());
            surface = surface.dynamic_background(move || {
                if button && hovered.get() && enabled() {
                    return over();
                }
                match (&fill, role) {
                    (Some(fill), _) => fill(),
                    (None, Some(role)) => theme.with(|t| role_fill(role, t)),
                    (None, None) => CLEAR,
                }
            });
        }
        None => {
            if let Some(color) = fill {
                surface = surface.dynamic_background(color);
            }
        }
    }
    if button {
        // A click that was on its way when it was disabled comes to nothing.
        let (press, may) = (c.emitter(NodeEventKind::Invoked), enabled.clone());
        surface = surface
            .on_click(move || {
                if untrack(|| may()) {
                    press();
                }
            })
            .on_hover(move |inside| hovered.set(inside));
        let el = crate::view::ElementBuilder::el_mut(&mut surface);
        let focusable = enabled.clone();
        el.push_dynamic(Prop::Focusable, move || focusable());
        el.push_dynamic(Prop::Enabled, move || enabled());
    }
    if let Some(menu) = c.client_menu() {
        surface = surface.context_menu(move || menu());
    }
    surface = surface.on_focus(c.focus_emitter());
    if let Some(color) = c.color("borderColor") {
        surface = surface.border_color(color);
    }
    if let Some(width) = c.length("borderWidth") {
        surface = surface.border_width(width);
    }
    if let Some(radius) = c.length("cornerRadius") {
        surface = surface.corner_radius(radius);
    }
    if let Some(label) = c.opt_text("a11yLabel") {
        surface = surface.a11y_label(label);
    }
    c.control(surface).into()
})
.doc(
    "A surface in a role: the platform's own background, border and radius for \
     it, or the theme's. The colours and lengths override the role's look; with \
     no role they are all there is. With a listener for `Invoked` when it is first \
     shown it is a button, and stays one: a click, Space, or Return where the \
     platform's buttons take it, presses it. `enabled` switches it off.",
)
.client_props(WIDGET_PROPS)
.takes_context_menu()
.events(&["Invoked", "FocusChanged"])
.props(&[
    PropSpec::choice(
        "role",
        &[
            "None", "Group", "Sidebar", "Toolbar", "Card", "Banner", "Popover",
        ],
        "Group",
        "What the surface is: a group unless set. `None` for a plain container, which \
         is what Rust's `Surface::new()` makes.",
    ),
    focus_ring_prop(
        "Whether the surface has a focus ring while it has the keyboard focus: as the platform has it, also where the platform would have none (`Shown`: still not after a press of the pointer), or none at all (`Hidden`: then show in another way where the focus is). Nothing on iPad.",
    ),
    PropSpec::color("background", "The fill (the role's when unset).").bound(),
    PropSpec::color(
        "hoverBackground",
        "The fill while the pointer is over it and a press would do something, \
         instead of `background`.",
    )
    .bound(),
    PropSpec::flag(
        "enabled",
        true,
        "Whether it can be pressed, for one that listens for `Invoked`.",
    )
    .bound(),
    PropSpec::length("padding", "The space around its content (none when unset)."),
    PropSpec::choice(
        "align",
        ALIGNS,
        "Default",
        "Cross-axis alignment of the content (stretched by default).",
    ),
    PropSpec::choice(
        "justify",
        JUSTIFIES,
        "Start",
        "Where the content is along the surface's height.",
    ),
    PropSpec::color(
        "borderColor",
        "The border's colour (the role's when unset).",
    ),
    PropSpec::length("borderWidth", "The border's width (the role's when unset)."),
    PropSpec::length(
        "cornerRadius",
        "Every corner's radius (the role's when unset).",
    ),
    PropSpec::opt_text(
        "a11yLabel",
        "The accessible name. Unset, the platform names a button from its visible text.",
    ),
])
.slots(&[SlotSpec::new("children", "The surface's content.")]);

/// Whether the pointer is over a surface, kept across its builds.
#[derive(Clone)]
struct Hovered(Signal<bool>);

// --- Text -------------------------------------------------------------------------

const TEXT_ROLES: &[(&str, Option<TextRole>)] = &[
    ("None", None),
    ("LargeTitle", Some(TextRole::LargeTitle)),
    ("Title1", Some(TextRole::Title1)),
    ("Title2", Some(TextRole::Title2)),
    ("Title3", Some(TextRole::Title3)),
    ("Headline", Some(TextRole::Headline)),
    ("Body", Some(TextRole::Body)),
    ("Callout", Some(TextRole::Callout)),
    ("Footnote", Some(TextRole::Footnote)),
    ("Caption", Some(TextRole::Caption)),
];

pub(crate) static TEXT: CompositeSpec = CompositeSpec::new("Text", "view::Text", |c| {
    let content = c.bound::<String>("text");
    let mut text = Text::dynamic(move || content.get());
    if let Some(role) = pick(c, "role", TEXT_ROLES) {
        text = text.text_style(role);
    }
    // After the role: what is given wins over that part of it alone.
    if let Some(size) = positive(c, "fontSize") {
        text = text.font_size(size);
    }
    text = text.themed_font(family(c).as_slice(), figures(c));
    if let Some(multiple) = positive(c, "lineHeight") {
        text = text.line_height(multiple);
    }
    if let Value::Int(weight) = c.value("weight") {
        text = text.weight(FontWeight(weight.clamp(1, 1000) as u16));
    }
    if let Some(color) = c.bound_color("color") {
        text = text.dynamic_color(color);
    }
    if c.choice("align") != "Start" {
        text = text.align_text(pick(
            c,
            "align",
            &[
                ("Start", TextAlign::Start),
                ("Center", TextAlign::Center),
                ("End", TextAlign::End),
            ],
        ));
    }
    if c.flag("wrap") {
        text = text.wrap();
    }
    if let Value::Int(lines @ 1..) = c.value("lineLimit") {
        text = text.line_limit(lines.min(u32::MAX as i64) as u32);
    }
    if c.choice("truncation") != "None" {
        text = text.truncation(pick(
            c,
            "truncation",
            &[
                ("None", Truncation::None),
                ("End", Truncation::End),
                ("Middle", Truncation::Middle),
            ],
        ));
    }
    if c.flag("selectable") {
        text = text.selectable(true);
    }
    if let Some(label) = c.opt_text("a11yLabel") {
        text = text.a11y_label(label);
    }
    if c.flag("a11yHidden") {
        text = text.a11y_hidden(true);
    }
    if let Some(cursor) = cursor(c) {
        text = text.cursor(cursor);
    }
    if let Some(menu) = c.client_menu() {
        text = text.context_menu(move || menu());
    }
    c.control(text).into()
})
.doc("Text, in a role of the theme's type scale and a colour of its palette.")
.client_props(WIDGET_PROPS)
.props(&[
    PropSpec::text("text", "The text; a new one is patched in place.")
        .bound()
        .required(),
    PropSpec::choice(
        "role",
        &[
            "None",
            "LargeTitle",
            "Title1",
            "Title2",
            "Title3",
            "Headline",
            "Body",
            "Callout",
            "Footnote",
            "Caption",
        ],
        "None",
        "The role in the type scale: its size, weight and family.",
    ),
    PropSpec::color(
        "color",
        "The colour (the platform's label colour when unset).",
    )
    .bound(),
    PropSpec::choice(
        "align",
        &["Start", "Center", "End"],
        "Start",
        "How the lines align within the text's width.",
    ),
    PropSpec::new(
        "weight",
        PropType::Int,
        PropDefault::Null,
        "A numeric weight from 1 to 1000 (400 is regular, 700 bold), over the role's.",
    ),
    FONT_SIZE,
    FONT_FAMILY,
    FIGURES,
    PropSpec::new(
        "lineHeight",
        PropType::Number,
        PropDefault::Null,
        "The height of a line, as a multiple of the font's own. A platform without line heights leaves it out.",
    ),
    PropSpec::flag(
        "wrap",
        false,
        "Wrap onto more lines at the available width.",
    ),
    PropSpec::new(
        "lineLimit",
        PropType::Int,
        PropDefault::Int(0),
        "Show at most this many lines (0 for no limit).",
    ),
    PropSpec::choice(
        "truncation",
        &["None", "End", "Middle"],
        "None",
        "Where an ellipsis goes in text that does not fit.",
    ),
    PropSpec::flag(
        "selectable",
        false,
        "Let the user select and copy the text.",
    ),
    PropSpec::opt_text(
        "a11yLabel",
        "The accessible name, when the text is not enough.",
    ),
    PropSpec::flag(
        "a11yHidden",
        false,
        "Leave it out of the accessibility tree (decoration only).",
    ),
    CURSOR,
])
.takes_context_menu();
