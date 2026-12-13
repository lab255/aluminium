//! `layout_metrics()` measured from libadwaita's own widgets.
//!
//! GNOME's spacing lives in libadwaita's stylesheet and widget defaults, not
//! in a table: the backend builds the widgets that carry each metric (a
//! preferences page with two groups, an action row, a header bar, a clamp,
//! a split view, a button) in an unmapped window, lays them out, and reads
//! the spacing off their allocations. Each metric's source:
//!
//! | metric | source |
//! |---|---|
//! | `window_margin` | a preferences page: its first group's inset from the page's side |
//! | `group` | the gap between a preferences page's two groups |
//! | `section_header` | a preferences group: its header's text to its list |
//! | `button` | a header bar's packed buttons: the gap between two |
//! | `row_inset_horizontal` | an action row in a boxed list: its title's inset from the row's side |
//! | `row_inset_vertical` | the same, taller than its minimum: its title's inset from the row's top |
//! | `row_height_*` | a lone action row's height in a boxed list (GNOME rows have one size) |
//! | `content_max_width` | `AdwClamp`'s maximum size |
//! | `sidebar_width` | `AdwOverlaySplitView`'s sidebar width range (ideal: the starting table's, within it) |
//! | `min_hit_target` | a text button's minimum height |
//! | `control`, `related` | GNOME's HIG constants: no widget carries them |
//!
//! Without libadwaita the starting table is used unchanged.

use aluminium_core::theme::LayoutMetrics;

/// The layout metrics: measured with libadwaita, else GNOME's table.
pub(crate) fn measured() -> LayoutMetrics {
    #[cfg(feature = "libadwaita")]
    if super::adw::enabled() {
        return adw::measure();
    }
    LayoutMetrics::gnome()
}

#[cfg(feature = "libadwaita")]
pub(crate) mod adw {
    use aluminium_core::theme::{LayoutMetrics, WidthRange};
    use gtk4::graphene;
    use gtk4::prelude::*;
    use libadwaita::prelude::*;

    /// The width everything is laid out at: a narrow window's (below the
    /// clamp's tightening threshold, so a group's inset is the page's
    /// margin alone).
    const PAGE_WIDTH: i32 = 360;

    /// Each metric's raw measurement: what the layout metrics are made of,
    /// and what the tests compare them with.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Sources {
        pub window_margin: f32,
        pub group: f32,
        pub section_header: f32,
        pub button: f32,
        pub row_inset_horizontal: f32,
        pub row_inset_vertical: f32,
        pub row_height: f32,
        pub content_max_width: f32,
        pub sidebar_min: f32,
        pub sidebar_max: f32,
        pub min_hit_target: f32,
    }

    /// Lay `widget` out at `width` and its natural height there, inside an
    /// unmapped window, so the stylesheet applies.
    fn lay_out(window: &gtk4::Window, widget: &impl IsA<gtk4::Widget>, width: i32) {
        window.set_child(Some(widget));
        let (_, natural, _, _) = widget.measure(gtk4::Orientation::Vertical, width);
        let _ = widget.measure(gtk4::Orientation::Horizontal, -1);
        widget.allocate(width, natural, -1, None);
    }

    /// `widget`'s bounds in `root`'s coordinates.
    fn bounds(widget: &impl IsA<gtk4::Widget>, root: &impl IsA<gtk4::Widget>) -> graphene::Rect {
        widget
            .compute_bounds(root)
            .expect("laid out under the same root")
    }

    /// Every widget under `root` (breadth first), `root` included.
    fn descendants(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
        let mut all = vec![root.clone()];
        let mut next = 0;
        while next < all.len() {
            let mut child = all[next].first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                all.push(widget);
            }
            next += 1;
        }
        all
    }

    /// The first widget under `root` with CSS name `name` and `class`.
    fn find(root: &impl IsA<gtk4::Widget>, name: &str, class: Option<&str>) -> gtk4::Widget {
        descendants(root.upcast_ref())
            .into_iter()
            .find(|w| w.css_name() == name && class.is_none_or(|c| w.has_css_class(c)))
            .unwrap_or_else(|| panic!("no {name} {class:?} in libadwaita's widget"))
    }

    fn row(title: &str) -> libadwaita::ActionRow {
        let row = libadwaita::ActionRow::new();
        row.set_title(title);
        row
    }

    /// Measure every source (see the module docs). GTK and libadwaita must
    /// be initialized.
    pub fn sources() -> Sources {
        let window = gtk4::Window::new();

        // A preferences page: two titled groups (the first described).
        let page = libadwaita::PreferencesPage::new();
        let first = libadwaita::PreferencesGroup::new();
        first.set_title("Group");
        first.set_description(Some("Description"));
        first.add(&row("Row"));
        let second = libadwaita::PreferencesGroup::new();
        second.set_title("Group");
        second.add(&row("Row"));
        page.add(&first);
        page.add(&second);
        lay_out(&window, &page, PAGE_WIDTH);
        let first_bounds = bounds(&first, &page);
        let second_bounds = bounds(&second, &page);
        let window_margin = first_bounds.x();
        let group = second_bounds.y() - (first_bounds.y() + first_bounds.height());
        let labels = bounds(&find(&first, "box", Some("labels")), &page);
        let list = bounds(&find(&first, "list", Some("boxed-list")), &page);
        let section_header = list.y() - (labels.y() + labels.height());

        // An action row in a boxed list (GNOME's grouped rows): its
        // minimum, and one made taller by its title.
        let in_list = |row: &libadwaita::ActionRow| {
            let list = gtk4::ListBox::new();
            list.add_css_class("boxed-list");
            list.append(row);
            lay_out(&window, &list, PAGE_WIDTH);
        };
        let single = row("Row");
        in_list(&single);
        let row_height = bounds(&single, &single.parent().expect("its list")).height();
        let tall = row("Line\nLine\nLine\nLine");
        in_list(&tall);
        // In the list's coordinates: a widget's own start inside its
        // padding.
        let list = tall.parent().expect("its list");
        let title = bounds(&find(&tall, "box", Some("title")), &list);
        let edge = bounds(&tall, &list);
        // From the leading edge, which is the right one right to left.
        let row_inset_horizontal = if tall.direction() == gtk4::TextDirection::Rtl {
            (edge.x() + edge.width()) - (title.x() + title.width())
        } else {
            title.x() - edge.x()
        };
        let row_inset_vertical = title.y() - edge.y();

        // A header bar with two packed buttons.
        let bar = libadwaita::HeaderBar::new();
        bar.set_show_start_title_buttons(false);
        bar.set_show_end_title_buttons(false);
        let a = gtk4::Button::with_label("A");
        let b = gtk4::Button::with_label("B");
        bar.pack_start(&a);
        bar.pack_start(&b);
        lay_out(&window, &bar, PAGE_WIDTH);
        // The space between them, whichever side B is packed on (B is
        // left of A right to left).
        let (ra, rb) = (bounds(&a, &bar), bounds(&b, &bar));
        let button = f32::max(
            rb.x() - (ra.x() + ra.width()),
            ra.x() - (rb.x() + rb.width()),
        );
        let min_hit_target = a.measure(gtk4::Orientation::Vertical, -1).0 as f32;

        let split = libadwaita::OverlaySplitView::new();
        let sources = Sources {
            window_margin,
            group,
            section_header,
            button,
            row_inset_horizontal,
            row_inset_vertical,
            row_height,
            content_max_width: libadwaita::Clamp::new().maximum_size() as f32,
            sidebar_min: split.min_sidebar_width() as f32,
            sidebar_max: split.max_sidebar_width() as f32,
            min_hit_target,
        };
        window.destroy();
        sources
    }

    /// `range`'s ideal, kept within a measured `min`..=`max`.
    fn within(range: WidthRange, min: f32, max: f32) -> WidthRange {
        WidthRange::new(min, range.ideal.clamp(min, max), max)
    }

    /// The layout metrics, from [`sources`].
    pub(crate) fn measure() -> LayoutMetrics {
        let s = sources();
        let mut metrics = LayoutMetrics::gnome();
        metrics.window_margin = s.window_margin;
        metrics.group = s.group;
        metrics.section_header = s.section_header;
        metrics.button = s.button;
        metrics.row_inset_horizontal = s.row_inset_horizontal;
        metrics.row_inset_vertical = s.row_inset_vertical;
        metrics.row_height_small = s.row_height;
        metrics.row_height_regular = s.row_height;
        metrics.row_height_large = s.row_height;
        metrics.content_max_width = Some(s.content_max_width);
        metrics.sidebar_width = within(metrics.sidebar_width, s.sidebar_min, s.sidebar_max);
        metrics.min_hit_target = s.min_hit_target;
        metrics
    }
}
