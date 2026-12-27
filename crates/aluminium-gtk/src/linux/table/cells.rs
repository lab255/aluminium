//! A table cell on GTK: [`CellView`], the widget a list item factory makes
//! for one column, reused by GTK for whatever row it binds. It shows a
//! cell's title, detail and icon in the theme's fonts, laid out as the
//! composed list lays out a row (`list.rs`'s `ListRow`): the icon at the
//! lead inset, the text `Space::Control` after it, the title and detail
//! centred on the row as one block, a hosted view's room kept at the
//! trailing edge. A row the table does not hold is a placeholder: its
//! height, and nothing else.
//!
//! Its height is the row's, from the core ([`CellView::set_height`]): GTK
//! sizes the row from it, so the bound rows are exactly as tall as the
//! core measured them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{
    CellTone, HostedPlacement, RowId, TableCell, TableIcon, TextAlign, TextMeasurer, TextStyle,
    Truncation,
};
use aluminium_core::theme::{Space, TextRole, ThemeSnapshot};
use aluminium_core::Figures;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

/// The fonts and metrics cells are laid out with: the theme's, read once
/// per theme (`ThemeSnapshot` compares equal while nothing drawn would
/// differ).
pub(crate) struct Paint {
    pub(super) theme: ThemeSnapshot,
    title_attrs: pango::AttrList,
    title_digits_attrs: pango::AttrList,
    detail_attrs: pango::AttrList,
    title_style: TextStyle,
    detail_style: TextStyle,
    title_line: f64,
    detail_line: f64,
    /// The inset before a cell's icon or text.
    pub(super) lead: f64,
    /// The inset after a cell's text or hosted view.
    pub(super) pad: f64,
    pub(super) gap: f64,
    pub(super) icon: f64,
    /// The header's height: `theme::table_header_height`.
    pub(super) header: f64,
    /// Whether the rows are a sidebar's, with its inset.
    pub(super) sidebar: bool,
    measurer: Rc<dyn TextMeasurer>,
}

impl Paint {
    pub(super) fn new(theme: ThemeSnapshot, sidebar: bool, measurer: Rc<dyn TextMeasurer>) -> Self {
        let th = theme.theme();
        let inset = f64::from(aluminium_core::theme::row_inset(th, sidebar));
        let body = theme.type_style(TextRole::Body);
        let footnote = theme.type_style(TextRole::Footnote);
        let title_style = body.text_style();
        let mut digits = title_style.clone();
        digits.figures = Figures::Tabular;
        let detail_style = footnote.text_style();
        let line = |style: &TextStyle| f64::from(measurer.measure("Xg", style, None).height);
        Self {
            title_attrs: super::super::font::style_attrs(&title_style),
            title_digits_attrs: super::super::font::style_attrs(&digits),
            detail_attrs: super::super::font::style_attrs(&detail_style),
            title_line: line(&title_style),
            detail_line: line(&detail_style),
            title_style,
            detail_style,
            lead: inset,
            pad: inset,
            gap: f64::from(th.space(Space::Control)),
            icon: f64::from(th.layout.row_icon_size),
            header: f64::from(aluminium_core::theme::table_header_height(th, &body)),
            measurer,
            sidebar,
            theme,
        }
    }

    /// The height `text` takes in the title's (or the detail's) font at
    /// `width`, in at most `lines` lines: whole lines, as the core measures
    /// a label.
    fn text_height(&self, text: &str, detail: bool, width: f64, lines: u8) -> f64 {
        if text.is_empty() {
            return 0.0;
        }
        let (style, line) = if detail {
            (&self.detail_style, self.detail_line)
        } else {
            (&self.title_style, self.title_line)
        };
        if lines <= 1 {
            return line;
        }
        let measured = f64::from(
            self.measurer
                .measure(text, style, Some(width.max(1.0) as f32))
                .height,
        );
        measured.clamp(line, line * f64::from(lines))
    }
}

/// What a cell view shows: the row and its index, and its content.
#[derive(Default)]
pub(crate) struct Shown {
    /// `None`: a placeholder.
    pub(crate) row: Option<RowId>,
    pub(crate) index: u32,
    pub(crate) column: usize,
    pub(crate) cell: Option<TableCell>,
    pub(crate) align: TextAlign,
}

mod imp {
    use super::*;

    pub struct CellView {
        pub(super) icon: gtk4::Picture,
        pub(super) title: gtk4::Label,
        pub(super) detail: gtk4::Label,
        pub(super) height: Cell<f32>,
        pub(super) shown: RefCell<Shown>,
        pub(super) paint: RefCell<Option<Rc<Paint>>>,
        /// The lead inset under a header: the header title's.
        pub(super) lead: Cell<Option<f64>>,
    }

    impl Default for CellView {
        fn default() -> Self {
            let label = |class: &str| {
                let l = gtk4::Label::new(None);
                l.set_xalign(0.0);
                l.set_yalign(0.0);
                l.set_ellipsize(pango::EllipsizeMode::End);
                l.set_single_line_mode(false);
                l.add_css_class(class);
                l
            };
            let icon = gtk4::Picture::new();
            // Coloured by the look's rules for the row's state, as the
            // title is (see `snapshot`).
            icon.add_css_class("alu-cell-icon");
            Self {
                icon,
                title: label("alu-cell-title"),
                detail: label("alu-cell-detail"),
                height: Cell::new(0.0),
                shown: RefCell::default(),
                paint: RefCell::default(),
                lead: Cell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CellView {
        const NAME: &'static str = "AluminiumTableCell";
        type Type = super::CellView;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("alu-cell");
        }
    }

    impl ObjectImpl for CellView {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            self.icon.set_parent(&*obj);
            self.title.set_parent(&*obj);
            self.detail.set_parent(&*obj);
            self.icon.set_can_target(false);
            self.title.set_can_target(false);
            self.detail.set_can_target(false);
            obj.set_overflow(gtk4::Overflow::Hidden);
        }

        fn dispose(&self) {
            self.icon.unparent();
            self.title.unparent();
            self.detail.unparent();
        }
    }

    impl WidgetImpl for CellView {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                // The column's width decides; a cell asks for none.
                gtk4::Orientation::Horizontal => (0, 0, -1, -1),
                _ => {
                    let h = self.height.get().max(0.0).ceil() as i32;
                    (h, h, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.obj().place(f64::from(width), f64::from(height));
        }

        /// The icon in its CSS colour (the row's state's title colour, as
        /// the composed row tints its icon), set before it is drawn.
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            if self.icon.is_visible() {
                super::super::super::icons::retint(&self.icon, self.icon.color());
            }
            self.parent_snapshot(snapshot);
        }
    }
}

glib::wrapper! {
    /// See the module documentation.
    pub struct CellView(ObjectSubclass<imp::CellView>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for CellView {
    fn default() -> Self {
        glib::Object::new()
    }
}

fn ellipsize(truncation: Truncation) -> pango::EllipsizeMode {
    match truncation {
        Truncation::Middle => pango::EllipsizeMode::Middle,
        Truncation::None => pango::EllipsizeMode::None,
        _ => pango::EllipsizeMode::End,
    }
}

fn xalign(align: TextAlign) -> f32 {
    match align {
        TextAlign::Center => 0.5,
        TextAlign::End => 1.0,
        _ => 0.0,
    }
}

impl CellView {
    /// The row's height, from the core (or the estimate, for a row the
    /// table does not hold).
    pub(crate) fn set_height(&self, height: f32) {
        let imp = self.imp();
        if imp.height.get() != height {
            imp.height.set(height);
            self.queue_resize();
        }
    }

    /// The lead inset under a header (the header title's), or `None` for
    /// the theme's (a list, whose composed twin it must match).
    pub(crate) fn set_lead(&self, lead: Option<f64>) {
        if self.imp().lead.get() != lead {
            self.imp().lead.set(lead);
            self.queue_allocate();
        }
    }

    /// What it shows now.
    pub(crate) fn shown(&self) -> std::cell::Ref<'_, Shown> {
        self.imp().shown.borrow()
    }

    /// The title as drawn: empty for a placeholder.
    pub(crate) fn title_text(&self) -> String {
        let imp = self.imp();
        if imp.title.is_visible() {
            imp.title.text().to_string()
        } else {
            String::new()
        }
    }

    /// The title label (for tests: where its text is drawn).
    pub(crate) fn title_label(&self) -> &gtk4::Label {
        &self.imp().title
    }

    /// Show `cell` (`None`: a placeholder, which shows nothing) of row
    /// `index`, whose id is `row`, in column `column`.
    pub(crate) fn configure(
        &self,
        cell: Option<&TableCell>,
        row: Option<RowId>,
        index: u32,
        column: usize,
        align: TextAlign,
        paint: &Rc<Paint>,
    ) {
        let imp = self.imp();
        let same = {
            let shown = imp.shown.borrow();
            shown.row == row
                && shown.index == index
                && shown.column == column
                && shown.align == align
                && shown.cell.as_ref() == cell
                && imp
                    .paint
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| Rc::ptr_eq(p, paint))
        };
        if same {
            return;
        }
        imp.paint.replace(Some(paint.clone()));
        let (title, detail) = (&imp.title, &imp.detail);
        match cell {
            Some(cell) => {
                title.set_text(&cell.text);
                detail.set_text(&cell.detail);
                title.set_attributes(Some(if cell.digits {
                    &paint.title_digits_attrs
                } else {
                    &paint.title_attrs
                }));
                detail.set_attributes(Some(&paint.detail_attrs));
                let lines = |n: u8| i32::from(n.max(1));
                title.set_lines(lines(cell.text_lines));
                detail.set_lines(lines(cell.detail_lines));
                title.set_wrap(cell.text_lines > 1);
                detail.set_wrap(cell.detail_lines > 1);
                title.set_wrap_mode(pango::WrapMode::WordChar);
                detail.set_wrap_mode(pango::WrapMode::WordChar);
                title.set_ellipsize(ellipsize(cell.truncation));
                detail.set_ellipsize(ellipsize(cell.detail_truncation));
                title.set_xalign(xalign(align));
                detail.set_xalign(xalign(align));
                if cell.tone == CellTone::Secondary {
                    title.add_css_class("alu-cell-secondary");
                } else {
                    title.remove_css_class("alu-cell-secondary");
                }
                let icon = match &cell.icon {
                    Some(TableIcon::Icon(icon)) => Some(*icon),
                    _ => None,
                };
                super::super::icons::show(&imp.icon, icon, None);
                self.update_property(&[gtk4::accessible::Property::Label(&cell.text)]);
            }
            None => {
                title.set_text("");
                detail.set_text("");
                super::super::icons::show(&imp.icon, None, None);
                self.reset_property(gtk4::AccessibleProperty::Label);
            }
        }
        title.set_visible(cell.is_some_and(|c| !c.text.is_empty()));
        detail.set_visible(cell.is_some_and(|c| !c.detail.is_empty()));
        imp.icon.set_visible(cell.is_some_and(|c| c.icon.is_some()));
        imp.shown.replace(Shown {
            row,
            index,
            column,
            cell: cell.cloned(),
            align,
        });
        self.queue_allocate();
    }

    /// Lay the icon and text out in `width` × `height`.
    fn place(&self, w: f64, h: f64) {
        let imp = self.imp();
        let Some(paint) = imp.paint.borrow().clone() else {
            return;
        };
        let shown = imp.shown.borrow();
        let hide = |widget: &gtk4::Widget| {
            if widget.is_visible() {
                widget.allocate(0, 0, -1, None);
            }
        };
        let Some(cell) = shown.cell.as_ref() else {
            hide(imp.icon.upcast_ref());
            hide(imp.title.upcast_ref());
            hide(imp.detail.upcast_ref());
            return;
        };
        if cell
            .hosted
            .is_some_and(|hosted| hosted.placement == HostedPlacement::Fill)
        {
            // The hosted view is the whole cell.
            hide(imp.icon.upcast_ref());
            hide(imp.title.upcast_ref());
            hide(imp.detail.upcast_ref());
            return;
        }
        let mut left = imp.lead.get().unwrap_or(paint.lead);
        let mut right = w - paint.pad;
        if let Some(hosted) = cell.hosted {
            if hosted.width > 0.0 {
                right -= f64::from(hosted.width) + paint.gap;
            }
        }
        let at = |widget: &gtk4::Widget, x: f64, y: f64, width: f64, height: f64| {
            let _ = widget.measure(gtk4::Orientation::Horizontal, -1);
            let _ = widget.measure(gtk4::Orientation::Vertical, width.max(0.0) as i32);
            widget.allocate(
                width.max(0.0).round() as i32,
                height.max(0.0).round() as i32,
                -1,
                Some(
                    gtk4::gsk::Transform::new()
                        .translate(&gtk4::graphene::Point::new(x as f32, y as f32)),
                ),
            );
        };
        if cell.icon.is_some() {
            let size = paint.icon.round();
            let y = ((h - size) / 2.0).round();
            at(imp.icon.upcast_ref(), left.round(), y, size, size);
            left += size + paint.gap;
        } else {
            hide(imp.icon.upcast_ref());
        }
        // Without a header (a list) the text sits as the composed row's
        // labels draw theirs: inset in their frame by the labels' padding
        // (`lists-pair`). Under a header it lines up with the titles.
        if imp.lead.get().is_none() {
            let inset = f64::from(super::super::css::LABEL_PADDING_X);
            left += inset;
            right -= inset;
        }
        let width = (right - left).max(0.0);
        let title_h = paint.text_height(&cell.text, false, width, cell.text_lines);
        let detail_h = paint.text_height(&cell.detail, true, width, cell.detail_lines);
        let block = title_h + detail_h;
        // Centred as the layout rounds a centred child: to whole points.
        let mut y = ((h - block) / 2.0).round();
        let left = left.round();
        let width = (right.round() - left).max(0.0);
        if title_h > 0.0 {
            at(imp.title.upcast_ref(), left, y, width, title_h);
            y += title_h;
        } else {
            hide(imp.title.upcast_ref());
        }
        if detail_h > 0.0 {
            at(imp.detail.upcast_ref(), left, y, width, detail_h);
        } else {
            hide(imp.detail.upcast_ref());
        }
    }
}
