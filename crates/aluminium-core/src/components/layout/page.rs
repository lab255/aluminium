//! `Page`.

use super::{aligning_visible_edges, edit_style, ControlSizeScope};
use crate::protocol::ControlSize;
use crate::style::{Align, Dim, Edges, Fills, HeightToken, WidthToken};
use crate::theme::{Insets, Length, Space, TextRole};
use crate::view::{Column, ElementKind, ScopedView, Scroll, Text, View, ViewNode};

/// When a [`Page`] scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum PageScroll {
    /// The page's content is in a scroll view, which scrolls when the
    /// content is taller than the page. A growing `Scroll` among the
    /// page's own children (a list) fills the height the other children
    /// leave, so it scrolls itself while they fit, and keeps a few rows'
    /// height when they do not, so everything stays reachable. The page's
    /// structure does not depend on its children: adding a list never
    /// recreates the rest (a field being edited keeps its edit).
    #[default]
    Automatic,
    /// Never scroll: the page is its container's height and its content
    /// overflows (or a growing child shrinks) inside it.
    Never,
}

/// How wide a [`Page`]'s content grows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum PageWidth {
    /// A readable column: the content grows to the theme's
    /// [`content_max_width`](crate::theme::LayoutMetrics::content_max_width)
    /// and is centred beyond it. Right for a form, a preferences page or
    /// running text.
    #[default]
    Readable,
    /// The page's whole width, with no clamp. Right for a page that holds a
    /// split view, an editor, a canvas or a multi-column layout (a widget
    /// gallery), which a readable column would squeeze into the middle of
    /// a wide window.
    Full,
}

/// The props of a [`Page`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct PageProps {
    /// The page's title: a large [`TextRole::Title1`] heading above its
    /// content on Windows, the window's title on macOS and GNOME; `None`
    /// for none.
    pub title: Option<String>,
    /// The margin between the page's content and its edges. The default is
    /// [`Insets::PAGE`]: [`Space::WindowMargin`] at the sides and
    /// [`Space::WindowMarginBlock`] above and below.
    pub margin: Insets,
    /// How wide the content grows.
    pub width: PageWidth,
    /// The gap between the page's children.
    pub spacing: Length,
    /// When the page scrolls.
    pub scroll: PageScroll,
    /// The control size the page's controls inherit (see
    /// [`ControlSizeScope`]); `None` leaves them as they are.
    pub control_size: Option<ControlSize>,
    /// A stable identifier for UI tests (see [`Page::test_id`]).
    pub test_id: Option<String>,
}

impl Default for PageProps {
    fn default() -> Self {
        Self {
            title: None,
            margin: Insets::PAGE,
            width: PageWidth::Readable,
            spacing: Length::Space(Space::Control, 1.0),
            scroll: PageScroll::Automatic,
            control_size: None,
            test_id: None,
        }
    }
}

/// The content root of a window or pane (`DESIGN_SYSTEM.md` §6.3):
///
/// - fills the space it is given, and is exactly that tall, so a growing
///   child (a list) gets the room left over;
/// - keeps its content [`Space::WindowMargin`] from its leading and
///   trailing edges and [`Space::WindowMarginBlock`] from its top and
///   bottom (20 and 20 on macOS, 24 and 24 on Windows, 12 and 24 on
///   GNOME), stacking its children [`Space::Control`] apart;
/// - with [`PageWidth::Readable`] (the default), clamps its content to the
///   theme's
///   [`content_max_width`](crate::theme::LayoutMetrics::content_max_width)
///   (none on macOS, 1000 on Windows, 600 on GNOME), centred. A page that
///   holds a split view, an editor or a multi-column layout uses
///   [`PageWidth::Full`];
/// - shows an optional [`title`](Page::title): above its content on
///   Windows, in the window's title bar on macOS and GNOME;
/// - scrolls when its content is taller than it, a growing list inside it
///   filling the room the rest leaves (see [`PageScroll`]);
/// - pads by the window's insets (zero until the window reports them; WS-1
///   Phase D adds the event).
///
/// ```
/// use aluminium_core::prelude::*;
/// let ui: View = Page::new()
///     .child(Text::new("Nothing here yet").text_style(TextRole::Title2))
///     .into();
/// ```
pub struct Page {
    /// The page's props.
    pub props: PageProps,
    /// The `content` slot: the page's views, stacked in order.
    pub content: Vec<View>,
}

impl Page {
    /// An empty page with the default props.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_props(PageProps::default())
    }

    /// An empty page with `props`.
    pub fn with_props(props: PageProps) -> Self {
        Self {
            props,
            content: Vec::new(),
        }
    }

    /// The page's title. Windows shows it as a large in-content
    /// [`TextRole::Title1`] heading above the content; macOS and GNOME put
    /// it in the window's title bar instead (a window has one title,
    /// `DESIGN_SYSTEM.md` §6.4).
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.props.title = Some(title.into());
        self
    }

    /// A stable identifier for UI tests: the page's scroll view gets `id`
    /// (a page with [`PageScroll::Never`] has no native view of its own),
    /// and its [`title`](Page::title) heading `"{id}.title"`.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.props.test_id = Some(id.into());
        self
    }

    /// How wide the content grows (see [`PageWidth`]).
    pub fn width(mut self, width: PageWidth) -> Self {
        self.props.width = width;
        self
    }

    /// The margin: a [`Space`], an [`Insets`], points, or a
    /// `(horizontal, vertical)` pair. Replaces the default
    /// [`Insets::PAGE`].
    pub fn margin(mut self, margin: impl Into<Insets>) -> Self {
        self.props.margin = margin.into();
        self
    }

    /// The gap between children: a [`Space`] or points.
    pub fn gap(mut self, gap: impl Into<Length>) -> Self {
        self.props.spacing = gap.into();
        self
    }

    /// Another name for [`gap`](Self::gap).
    pub fn spacing(self, spacing: impl Into<Length>) -> Self {
        self.gap(spacing)
    }

    /// When the page scrolls.
    pub fn scroll(mut self, scroll: PageScroll) -> Self {
        self.props.scroll = scroll;
        self
    }

    /// The control size the page's controls inherit.
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.props.control_size = Some(size);
        self
    }

    /// Append a child view.
    pub fn child(mut self, child: impl Into<View>) -> Self {
        self.content.push(child.into());
        self
    }

    /// Append many child views.
    pub fn children(mut self, children: impl IntoIterator<Item = impl Into<View>>) -> Self {
        self.content.extend(children.into_iter().map(Into::into));
        self
    }
}

/// A growing `Scroll` child of a scrolling page (a list) takes only the
/// height the other children leave (flex basis 0, not its whole content),
/// and never less than the theme's list floor, so it scrolls itself while
/// the page fits and stays usable when the page has to scroll. An app's own
/// basis or minimum height wins. A scope (`ThemeScope`,
/// `ControlSizeScope`) mounts what it builds in its own place, so the rule
/// applies to that.
fn list_fills_the_rest(child: View) -> View {
    let place = child.place;
    let mut el = match child.node {
        ViewNode::Element(el) => el,
        ViewNode::Scoped(ScopedView {
            shape,
            build,
            scope,
            control,
            inline,
            told,
        }) => {
            return View {
                place,
                node: ViewNode::Scoped(ScopedView {
                    told,
                    shape,
                    build: Box::new(move || list_fills_the_rest(build())),
                    scope,
                    control,
                    inline,
                }),
            };
        }
        node => return View { node, place },
    };
    let s = &mut el.style;
    let fills = match s.grow_said() {
        Some(grow) => grow > 0.0,
        None => s.fills != Fills::No && s.height == Dim::Auto,
    };
    if el.kind == ElementKind::Scroll && fills {
        if s.grow_said().is_none() {
            s.fills = Fills::FromNothing;
        } else if s.flex_basis == Dim::Auto {
            s.flex_basis = Dim::Px(0.0);
        }
        if s.min_height == Dim::Auto {
            s.set_min_height_token(HeightToken::ListFloor);
        }
    }
    View {
        place,
        node: ViewNode::Element(el),
    }
}

/// The window's insets: the parts of it that content must keep clear of (a
/// transparent title bar, rounded corners). A constant until the window
/// reports them (WS-1 Phase D); then a page follows the window's.
fn window_insets() -> Edges {
    Edges::default()
}

/// Whether the idiom shows a page's title in its content (Windows: a large
/// in-content title) rather than in the window's title bar (macOS, GNOME;
/// `DESIGN_SYSTEM.md` §6.4).
fn title_in_content(theme: &crate::theme::Theme) -> bool {
    theme.idiom.platform == crate::theme::Platform::Windows
}

thread_local! {
    static NEXT_TITLE_CLAIM: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A page's title: a [`TextRole::Title1`] heading above its content where
/// the idiom puts it there, and the window's title otherwise (the heading
/// is then hidden, so it leaves no gap). Follows an idiom switch.
///
/// In the title bar, the title is the shown page's: a page mounted but not
/// shown (another tab's) leaves it, and a page that goes (removed, or its
/// title moved into the content) gives the window back the title it had.
fn page_title(title: String, test_id: Option<&str>) -> View {
    title_view(std::rc::Rc::new(move || title.clone()), test_id)
}

/// A page title that changes: the heading follows `title` (tracked), as a
/// tabbed settings page names its current pane (review r1 minor). Placed
/// as the first child of a [`Page`] without a title, it is that page's
/// title. In the title bar, the title is `title` when the page claims it.
pub(crate) fn dynamic_page_title(
    title: impl Fn() -> String + 'static,
    test_id: Option<&str>,
) -> View {
    title_view(std::rc::Rc::new(title), test_id)
}

fn title_view(title: std::rc::Rc<dyn Fn() -> String>, test_id: Option<&str>) -> View {
    let test_id = test_id.map(|id| format!("{id}.title"));
    View {
        place: None,
        node: ViewNode::Scoped(ScopedView {
            told: None,
            shape: crate::view::ViewShape::Unknown,
            build: Box::new(move || {
                let theme = crate::theme::use_theme();
                let in_content = crate::reactive::memo(move || theme.with(title_in_content));
                if let Some(window) = crate::runtime::WindowHandle::current() {
                    let claimant = NEXT_TITLE_CLAIM.with(|n| {
                        n.set(n.get() + 1);
                        n.get()
                    });
                    let shown = crate::reactive::use_context::<crate::components::shell::Shown>();
                    let title = title.clone();
                    let claiming = std::rc::Rc::new(std::cell::Cell::new(false));
                    {
                        let (window, claiming) = (window.clone(), claiming.clone());
                        crate::reactive::effect(move || {
                            let active =
                                !in_content.get() && shown.as_ref().is_none_or(|s| s.get());
                            if active && !claiming.get() {
                                window.claim_title(claimant, crate::reactive::untrack(|| title()));
                            } else if !active && claiming.get() {
                                window.release_title(claimant);
                            }
                            claiming.set(active);
                        });
                    }
                    crate::reactive::on_cleanup(move || {
                        if claiming.get() {
                            window.release_title(claimant);
                        }
                    });
                }
                // One line, cut short with an ellipsis where the pane is
                // narrower than the title (large text at a small window),
                // as a WinUI page header is.
                let mut heading = Text::dynamic(move || title())
                    .text_style(TextRole::Title1)
                    .truncation(crate::protocol::Truncation::End)
                    .hidden(move || !in_content.get());
                if let Some(id) = test_id {
                    heading = heading.test_id(id);
                }
                heading.into()
            }),
            scope: None,
            control: None,
            inline: None,
        }),
    }
}

impl From<Page> for View {
    fn from(page: Page) -> View {
        let PageProps {
            title,
            margin,
            width,
            spacing,
            scroll,
            control_size,
            test_id,
        } = page.props;
        let scrolls = scroll == PageScroll::Automatic;
        let mut content: Vec<View> = if scrolls {
            page.content.into_iter().map(list_fills_the_rest).collect()
        } else {
            page.content
        };
        if let Some(title) = title {
            content.insert(0, page_title(title, test_id.as_deref()));
        }
        // The readable column: as wide as the page up to the theme's
        // maximum, and as tall as the page, so a growing child gets the
        // room left over. A zero floor rather than flexbox's content-sized
        // one: overflow scrolls or clips inside.
        let content = Column::new()
            .gap(spacing)
            .grow()
            .min_height(0.0)
            .width_percent(100.0)
            .children(content);
        let content = aligning_visible_edges(content.into());
        let content = match width {
            PageWidth::Readable => {
                edit_style(content, |s| s.set_max_width_token(WidthToken::ContentMax))
            }
            PageWidth::Full => content,
        };
        // The margin, around the column, which is centred when clamped.
        let body = Column::new()
            .padding(margin)
            .align(Align::Center)
            .child(content);
        let insets = window_insets();
        let view: View = if scrolls {
            // At least the viewport's height, so the content still fills
            // the page when it is shorter (its `Spacer`s and growing
            // children act on the whole page).
            let body = edit_style(body.into(), |s| s.min_height = Dim::Percent(100.0));
            let scroll = Scroll::new(body);
            let scroll = match test_id {
                Some(id) => scroll.test_id(id),
                None => scroll,
            };
            scroll.grow().min_height(0.0).margin(insets).into()
        } else {
            body.grow().min_height(0.0).margin(insets).into()
        };
        match control_size {
            Some(size) => ControlSizeScope::new(size, view).into(),
            None => view,
        }
    }
}
