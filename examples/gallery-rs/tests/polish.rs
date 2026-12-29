//! Every gallery page passes the `polish` assertions (`DESIGN_SYSTEM.md`
//! §9.1) headless under each platform's design system (WAVE4B §3.2
//! acceptance): spacing on the scale, the window margin, aligned form
//! columns and leading edges, no clipped text (also at 200% text), hit
//! targets, the pixel grid, button order and contrast.
//!
//! Each page is mounted on its own at the window's default and minimum
//! size, light and dark. The page is what the detail pane shows; the
//! polish model does not read inside a `SplitView` yet (it sees the split
//! as one widget), so the whole window would hide every page from it.
//!
//! The page's content is tagged `page.content` ([`tag_page`]), so
//! `window_margin` measures it: the gallery's pages set no polish tags of
//! their own, and an untagged window is not checked.
//!
//! Failures another workstream owns are listed in [`KNOWN`], each with
//! its owner and the pages it happens on. Every entry must still match a
//! violation on each of its pages, so an entry fails once its fix lands
//! and is then deleted (as with the conformance expected-fail lists).
//! Contrast is waived only for [`native_text`]: text in one of the
//! platform's own secondary, status or accent colours, as the preset and
//! appearance resolve them, and not on the accent or the selection.
//!
//! One test per page, so the pages run in parallel.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;

use aluminium::protocol::{NativeParent, WidgetKind};
use aluminium::theme::ColorToken;
use aluminium::Appearance;
use aluminium_testkit::polish::{
    check_layout, mount_with, no_clipped_text, pixel_grid, Layout, MountOptions, Preset, Tag,
    Violation, PIXEL_GRID_SCALES,
};
use gallery::{Destination, Gallery};

use Destination as D;

/// A violation another workstream owns: on each of `pages`, of
/// `assertion`, whose message contains every one of `contains`.
struct Known {
    pages: &'static [Destination],
    assertion: &'static str,
    contains: &'static [&'static str],
}

impl Known {
    fn matches(&self, v: &Violation) -> bool {
        self.assertion == v.assertion && self.contains.iter().all(|c| v.message.contains(c))
    }
}

/// The text colours whose platform values are below 4.5:1 on the
/// platform's own backgrounds: secondary and tertiary labels, accent text,
/// links and the status colours (the Text page shows each on purpose).
/// The layout-level contrast check has no native-exception waiver yet
/// (WS-7 backlog: "use `Theme::contrast_issues` for the contrast
/// assertion").
const NATIVE_TEXT: [ColorToken; 8] = [
    ColorToken::SecondaryLabel,
    ColorToken::TertiaryLabel,
    ColorToken::AccentText,
    ColorToken::Link,
    ColorToken::Info,
    ColorToken::Success,
    ColorToken::Warning,
    ColorToken::Danger,
];

/// The fills [`NATIVE_TEXT`] is not waived on: the accent and the
/// selection, where text must take the accent's own text colour. (Its
/// waiver cannot name the backgrounds it is waived on: a group's card or
/// a field is translucent, and the check reports the colour it composites
/// to.)
const NOT_ON: [ColorToken; 2] = [ColorToken::Accent, ColorToken::SelectedBackground];

/// Whether `v` is a contrast violation of text in one of [`NATIVE_TEXT`],
/// not on one of [`NOT_ON`], with the colours `layout` (mounted under the
/// same preset and appearance) resolves them to.
fn native_text(layout: &Layout, v: &Violation) -> bool {
    let appearance = format!("({:?})", layout.appearance);
    v.assertion == "contrast"
        && v.message.ends_with(&appearance)
        && NATIVE_TEXT.iter().any(|fg| {
            v.message
                .contains(&format!("text {:?} on", layout.token(*fg)))
        })
        && !NOT_ON.iter().any(|bg| {
            v.message
                .contains(&format!(" on {:?} is", layout.token(*bg)))
        })
}

/// Tag the content of the page `layout` holds `page.content`: every
/// widget directly in the scroll view that fills the window. Panics when
/// there is no such content, so `window_margin` cannot pass by finding
/// nothing to measure.
fn tag_page(mut layout: Layout) -> Layout {
    let pages: Vec<_> = layout
        .nodes
        .iter()
        .filter(|n| n.top_level && n.kind == WidgetKind::Scroll)
        .filter(|n| {
            layout.windows.iter().any(|w| {
                w.id == n.window
                    && n.frame.x == 0.0
                    && n.frame.y == 0.0
                    && n.frame.width == w.width
                    && n.frame.height == w.height
            })
        })
        .map(|n| n.id)
        .collect();
    let mut tagged = 0;
    for node in &mut layout.nodes {
        if matches!(node.parent, NativeParent::ScrollContent(p) if pages.contains(&p)) {
            node.tags.extend(Tag::parse_all("page.content"));
            tagged += 1;
        }
    }
    assert!(tagged > 0, "no page content to tag");
    layout
}

/// Known failures, by owner. None is the gallery's own: each is a check
/// the app cannot satisfy, or a model limit, and is logged with its owner.
const KNOWN: &[Known] = &[
    // WS-10: a sidebar row's badge keeps the secondary label colour on
    // the selected row's accent fill (the Navigation page's nested
    // sidebar opens with its badged "All Notes" row selected).
    Known {
        pages: &[D::Navigation],
        assertion: "contrast",
        contains: &["Label", "\"8\""],
    },
    // WS-7 / WS-10: `Page` clamps a readable page to the GNOME preset's
    // 600pt and centres it, which `window_margin` does not allow for
    // (the leading inset at the default width is 180, not 12; at the
    // minimum width the margin is measured as it should be).
    Known {
        pages: &[
            D::Text,
            D::Forms,
            D::Lists,
            D::Dialogs,
            D::Feedback,
            D::Layout,
        ],
        assertion: "window_margin",
        contains: &["leading inset is 180, not exactly the window margin 12"],
    },
    // WS-2: themed controls under the Fluent and GNOME minimum hit target
    // (32pt, 34pt): the kits' themed controls (the kits' `fit_hit_target`
    // is off), and on the Navigation page the `Tabs` strip's segments
    // (WS-10).
    Known {
        pages: &[D::Navigation, D::Kit],
        assertion: "hit_targets",
        contains: &["Surface"],
    },
    // WS-7: `spacing_on_scale` measures only tagged frames, so an untagged
    // label between two rows (a matrix's state header, a form's section
    // title, a group's heading, a variant name taller than its row's
    // controls) reads as an off-scale gap between the rows around it; so
    // does an empty state centred in a fixed-height frame.
    Known {
        pages: &[D::Controls, D::Feedback, D::Kit],
        assertion: "spacing_on_scale",
        contains: &["vertical gap"],
    },
    // WS-7D: the inset check measures a tagged widget against its nearest
    // tagged container's edges, not the grid column, stack cell or
    // centring it sits in: a matrix's second column, a result beside its
    // button, a centred empty state and a banner's trailing button can
    // have neither inset on the scale.
    Known {
        pages: &[D::Lists, D::Kit],
        assertion: "spacing_on_scale",
        contains: &["is inset"],
    },
    // WS-7D: under the Fluent preset the Columns, Stacked and Validation
    // forms are still read as one form (their columns compared with each
    // other), and the grouped form's trailing-aligned controls are
    // compared by their leading edges.
    Known {
        pages: &[D::Forms],
        assertion: "form_columns_align",
        contains: &["leading"],
    },
    // WS-3: a split view's pane sizes are not snapped to the device pixel
    // grid in the layout pass, so the Navigation page's nested split (and the labels in
    // its panes) end between device pixels at 1.25x and 1.5x.
    Known {
        pages: &[D::Navigation],
        assertion: "pixel_grid",
        contains: &["device pixels at"],
    },
];

/// Known failures of the Forms page's icon and subtitle rows.
const FORM_ROWS_KNOWN: [Known; 2] = [
    // WS-7 / WS-10: as on the Forms page in [`KNOWN`].
    Known {
        pages: &[D::Forms],
        assertion: "window_margin",
        contains: &["leading inset is 180, not exactly the window margin 12"],
    },
    // WS-7: `form_columns_align` does not know `form.icon`: a stacked label
    // starts after its row's icon (WAVE6 §7.2), which starts at the
    // control's edge.
    Known {
        pages: &[D::Forms],
        assertion: "form_columns_align",
        contains: &["(stacked)", "\"Email\""],
    },
];

/// Known failures of the date and time pickers in the platform's design.
const PICKERS_KNOWN: [Known; 1] = [
    // By design: a date's parts, and the button beside them, are as high as
    // the inside of their field, which is itself the minimum under Fluent
    // and GNOME (32pt, 34pt).
    Known {
        pages: &[D::Controls],
        assertion: "hit_targets",
        contains: &["Surface"],
    },
];

/// Known failures of the pickers drawn by a kit: as the kits' controls on
/// the Design kit page in [`KNOWN`].
const KIT_PICKERS_KNOWN: [Known; 2] = [
    // WS-2: the kits' own control heights, as above.
    Known {
        pages: &[D::Kit],
        assertion: "hit_targets",
        contains: &["Surface"],
    },
    // WS-7: the kits' spacing is on their own scales; `spacing_on_scale`
    // measures by the platform's.
    Known {
        pages: &[D::Kit],
        assertion: "spacing_on_scale",
        contains: &["on the scale"],
    },
];

/// The page `destination` with fresh state, as the detail pane shows it.
fn content(destination: Destination) -> impl Fn() -> aluminium::View + Clone + 'static {
    move || gallery::page(Gallery::new(), destination)
}

/// The Forms page as the Show Form Rows command leaves it.
fn form_rows() -> aluminium::View {
    let gallery = Gallery::new();
    gallery.form_rows.set(true);
    gallery::page(gallery, D::Forms)
}

/// The Controls page as the Show Pickers command leaves it, in `design`.
fn pickers(design: usize) -> impl Fn() -> aluminium::View + Clone + 'static {
    move || {
        let gallery = Gallery::new();
        gallery.show_pickers.set(true);
        gallery.set_picker_design(design);
        gallery::page(gallery, D::Controls)
    }
}

/// [`pickers`] for the Show Color Pickers command.
fn colors(design: usize) -> impl Fn() -> aluminium::View + Clone + 'static {
    move || {
        let gallery = Gallery::new();
        gallery.show_colors.set(true);
        gallery.set_picker_design(design);
        gallery::page(gallery, D::Controls)
    }
}

/// Every assertion on `page` under every preset, at the default and the
/// minimum size, light and dark: each layout checked whole, its content
/// tagged as a page; the pixel grid at four scales and text at 200% on
/// the light one.
fn check_page(page: Destination) {
    let known: Vec<&Known> = KNOWN.iter().filter(|k| k.pages.contains(&page)).collect();
    check(&format!("{page:?}"), content(page), &known);
}

/// [`check_page`] on `content`, whose known failures are `entries`.
fn check(page: &str, content: impl Fn() -> aluminium::View + Clone + 'static, entries: &[&Known]) {
    let window = &gallery::app().windows[0];
    let sizes = [
        ("default", (window.width, window.height)),
        ("minimum", (window.min_width, window.min_height)),
    ];
    let mut matched = vec![false; entries.len()];
    let mut failures = Vec::new();
    for preset in Preset::ALL {
        for (which, size) in sizes {
            let what = format!("{page} {preset} {which} {size:?}");
            let base = MountOptions::new(preset, size);
            for appearance in [Appearance::Light, Appearance::Dark] {
                let options = base.clone().appearance(appearance);
                let layout = tag_page(mount_with(options.clone(), content.clone()));
                let mut found = check_layout(&layout);
                if appearance == Appearance::Light {
                    for scale in PIXEL_GRID_SCALES {
                        let scaled = mount_with(options.clone().scale(scale), content.clone());
                        found.extend(pixel_grid(&scaled));
                    }
                    let large = mount_with(options.clone().text_scale(2.0), content.clone());
                    found.extend(no_clipped_text(&large).into_iter().map(|mut v| {
                        v.message = format!("at 200% text: {}", v.message);
                        v
                    }));
                }
                for v in found {
                    if native_text(&layout, &v) {
                        continue;
                    }
                    match entries.iter().position(|k| k.matches(&v)) {
                        Some(i) => matched[i] = true,
                        None => failures.push(format!("{what} {appearance:?}: {v}")),
                    }
                }
            }
        }
    }
    for (k, matched) in entries.iter().zip(matched) {
        if !matched {
            failures.push(format!(
                "known {} failure ({:?}) no longer happens on {page}: take the page off its entry",
                k.assertion, k.contains
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{page}: {} polish violations:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn controls_page_passes_polish() {
    check_page(D::Controls);
}

#[test]
fn text_page_passes_polish() {
    check_page(D::Text);
}

#[test]
fn forms_page_passes_polish() {
    check_page(D::Forms);
}

/// The rows with icons and subtitles (the command's half of the page).
#[test]
fn form_rows_pass_polish() {
    check("Form rows", form_rows, &FORM_ROWS_KNOWN.each_ref());
}

/// The date and time pickers: the platform's, and drawn by each kit.
#[test]
fn pickers_pass_polish() {
    check("Pickers", pickers(0), &PICKERS_KNOWN.each_ref());
}

#[test]
fn pickers_in_aluminium_pass_polish() {
    check("Pickers in Aluminium", pickers(1), &[&KIT_PICKERS_KNOWN[0]]);
}

#[test]
fn pickers_in_graphite_pass_polish() {
    check(
        "Pickers in Graphite",
        pickers(2),
        &KIT_PICKERS_KNOWN.each_ref(),
    );
}

#[test]
fn pickers_in_sorbet_pass_polish() {
    check(
        "Pickers in Sorbet",
        pickers(3),
        &KIT_PICKERS_KNOWN.each_ref(),
    );
}

#[test]
fn pickers_in_paper_pass_polish() {
    check("Pickers in Paper", pickers(4), &[&KIT_PICKERS_KNOWN[0]]);
}

/// The colour pickers: the platform's, and drawn by each kit.
#[test]
fn color_pickers_pass_polish() {
    check("Color pickers", colors(0), &[]);
}

#[test]
fn color_pickers_in_aluminium_pass_polish() {
    check("Color pickers in Aluminium", colors(1), &[]);
}

#[test]
fn color_pickers_in_graphite_pass_polish() {
    check(
        "Color pickers in Graphite",
        colors(2),
        &KIT_PICKERS_KNOWN.each_ref(),
    );
}

#[test]
fn color_pickers_in_sorbet_pass_polish() {
    check(
        "Color pickers in Sorbet",
        colors(3),
        &[&KIT_PICKERS_KNOWN[1]],
    );
}

#[test]
fn color_pickers_in_paper_pass_polish() {
    check(
        "Color pickers in Paper",
        colors(4),
        &[&KIT_PICKERS_KNOWN[0]],
    );
}

#[test]
fn lists_page_passes_polish() {
    check_page(D::Lists);
}

#[test]
fn dialogs_page_passes_polish() {
    check_page(D::Dialogs);
}

#[test]
fn navigation_page_passes_polish() {
    check_page(D::Navigation);
}

#[test]
fn feedback_page_passes_polish() {
    check_page(D::Feedback);
}

#[test]
fn layout_page_passes_polish() {
    check_page(D::Layout);
}

#[test]
fn kit_page_passes_polish() {
    check_page(D::Kit);
}

/// The contrast waiver is the platforms' own secondary colours only: a
/// label in the window's background colour (1.18:1) is still a failure,
/// which the earlier waiver (every contrast failure on every page) hid.
#[test]
fn a_label_in_the_window_background_colour_is_not_waived() {
    use aluminium::{Page, Text};
    for preset in Preset::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let options = MountOptions::new(preset, (480.0, 400.0)).appearance(appearance);
            let layout = mount_with(options, || {
                Page::new()
                    .child(Text::new("Label").color(ColorToken::WindowBackground))
                    .child(Text::new("Secondary").color(ColorToken::SecondaryLabel))
                    .into()
            });
            let unwaived: Vec<_> = check_layout(&layout)
                .into_iter()
                .filter(|v| v.assertion == "contrast" && !native_text(&layout, v))
                .collect();
            assert!(
                unwaived.iter().any(|v| v.message.contains("\"Label\"")),
                "{preset} {appearance:?}: the window-coloured label passed: {unwaived:?}"
            );
            assert!(
                !unwaived.iter().any(|v| v.message.contains("\"Secondary\"")),
                "{preset} {appearance:?}: the secondary label is not waived"
            );
        }
    }
}

/// The margin is measured: a page with no margin fails `window_margin`
/// once tagged (untagged, the window was not checked and it passed).
#[test]
fn a_page_without_its_margin_fails_window_margin() {
    use aluminium::{Insets, Page, Text};
    use aluminium_testkit::polish::window_margin;
    for preset in Preset::ALL {
        let page = |margin: bool| {
            move || {
                let page = Page::new().child(Text::new("Content"));
                aluminium::View::from(if margin {
                    page
                } else {
                    page.margin(Insets::all(0.0))
                })
            }
        };
        let options = MountOptions::new(preset, (480.0, 400.0));
        let bare = tag_page(mount_with(options.clone(), page(false)));
        assert!(
            !window_margin(&bare).is_empty(),
            "{preset}: a page with no margin passed"
        );
        let kept = tag_page(mount_with(options, page(true)));
        assert_eq!(window_margin(&kept), Vec::new(), "{preset}");
    }
}

/// The leading edges of the visible widgets of `kind` that `picks` picks.
fn edges(
    layout: &Layout,
    kind: WidgetKind,
    picks: impl Fn(&aluminium_testkit::polish::Node) -> bool,
) -> Vec<f32> {
    let nodes = layout.nodes.iter();
    nodes
        .filter(|n| n.visible && n.kind == kind && picks(n))
        .map(|n| n.frame.x)
        .collect()
}

/// POL-W15: the groups of a demonstration share their column of labels: the
/// states of every matrix start at one edge, and so do the two fields of the
/// metrics form.
#[test]
fn a_demonstrations_groups_share_a_label_column() {
    for preset in Preset::ALL {
        for page in [D::Controls, D::Layout] {
            let layout = mount_with(MountOptions::new(preset, (960.0, 4000.0)), move || {
                gallery::page(Gallery::new(), page)
            });
            let (what, edges) = match page {
                D::Controls => (
                    "Rest headings",
                    edges(&layout, WidgetKind::Label, |n| n.text == "Rest"),
                ),
                // The fields beside the form's labels.
                _ => {
                    let rows: Vec<f32> = layout
                        .nodes
                        .iter()
                        .filter(|n| n.visible && matches!(n.text.as_str(), "Name" | "Email"))
                        .map(|n| n.frame.y + n.frame.height / 2.0)
                        .collect();
                    let beside = |y: f32, f: aluminium::Rect| y > f.y && y < f.y + f.height;
                    (
                        "fields",
                        edges(&layout, WidgetKind::TextInput, |n| {
                            rows.iter().any(|y| beside(*y, n.frame))
                        }),
                    )
                }
            };
            assert!(edges.len() >= 2, "{preset}: {what}: {edges:?}");
            assert!(
                edges.iter().all(|x| *x == edges[0]),
                "{preset}: {what} start at {edges:?}"
            );
        }
    }
}
