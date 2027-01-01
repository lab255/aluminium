//! What a cell shows and where: its title, detail and icon in the theme's
//! fonts, laid out as the composed list lays out a row (`list.rs`'s
//! `ListRow`): the icon `Space::Sm` in, the text `Space::Control` after it,
//! the title and detail centred on the row as one block, a hosted view's
//! room kept at the trailing edge.

use std::rc::Rc;

use aluminium_core::protocol::{
    HostedPlacement, TableCell, TableIcon, TextAlign, TextMeasurer, TextStyle, Truncation,
};
use aluminium_core::theme::{Space, TextRole, ThemeSnapshot};
use aluminium_core::Figures;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, DefinedClass};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityStaticTextRole, NSAppearanceCustomization, NSColor,
    NSColorSpace, NSFont, NSLineBreakMode, NSTextAlignment, NSTextField,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};

use super::view::AluCellView;

/// The fonts and metrics cells are laid out with: the theme's, read once
/// per theme (`ThemeSnapshot` compares equal while nothing drawn would
/// differ).
pub(in super::super) struct Paint {
    pub(super) theme: ThemeSnapshot,
    pub(super) title: Retained<NSFont>,
    pub(super) title_digits: Retained<NSFont>,
    pub(super) detail: Retained<NSFont>,
    title_style: TextStyle,
    detail_style: TextStyle,
    pub(super) title_line: f64,
    pub(super) detail_line: f64,
    /// The inset before a cell's icon or text.
    pub(super) lead: f64,
    /// The inset after a cell's text or hosted view.
    pub(super) pad: f64,
    pub(super) gap: f64,
    pub(super) icon: f64,
    /// Whether the rows are a sidebar's, with its inset.
    pub(super) sidebar: bool,
    measurer: crate::measure::MacTextMeasurer,
}

/// The inset before a cell's text under a header: none, so the text lines
/// up under the header's title, as in a native table (measured in the
/// pixels drawn: the label's own inset is the header cell's).
const NATIVE_LEAD: f64 = 0.0;

impl Paint {
    /// `under_header`: the table shows a header; its cells' text starts
    /// where AppKit draws the header's titles, as in a native table. A
    /// list (no header) keeps the theme's inset, as the composed rows it
    /// matches (`lists-pair`).
    pub(super) fn new(theme: ThemeSnapshot, under_header: bool, sidebar: bool) -> Self {
        let th = theme.theme();
        let inset = f64::from(aluminium_core::theme::row_inset(th, sidebar));
        let body = theme.type_style(TextRole::Body);
        let footnote = theme.type_style(TextRole::Footnote);
        let font = |s: &aluminium_core::theme::TypeStyle, figures: Figures| {
            crate::measure::system_font(s.size, s.weight, s.family, figures)
        };
        let measurer = crate::measure::MacTextMeasurer::new();
        let title_style = body.text_style();
        let detail_style = footnote.text_style();
        let line = |style: &TextStyle| f64::from(measurer.measure("Xg", style, None).height);
        Self {
            title: font(&body, body.figures),
            title_digits: font(&body, Figures::Tabular),
            detail: font(&footnote, footnote.figures),
            title_line: line(&title_style),
            detail_line: line(&detail_style),
            title_style,
            detail_style,
            lead: if under_header { NATIVE_LEAD } else { inset },
            pad: inset,
            gap: f64::from(th.space(Space::Control)),
            icon: f64::from(th.layout.row_icon_size),
            measurer,
            sidebar,
            theme,
        }
    }

    /// The height `text` takes in the title's (or the detail's) font at
    /// `width`, in at most `lines` lines: whole lines, as a label is
    /// measured by the core.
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

/// What a cell view lays out, from its row's content.
#[derive(Default)]
pub(in super::super) struct CellLayout {
    pub(super) cell: Option<TableCell>,
    pub(super) align: TextAlign,
    /// The inset after the text (`None`: the paint's).
    pub(super) trailing: Option<f64>,
    pub(super) paint: Option<Rc<Paint>>,
    /// The title is drawn in the detail's colour (`CellTone::Secondary`).
    pub(super) secondary: bool,
    /// The colour the icon is tinted with.
    pub(super) icon_tint: Option<Retained<NSColor>>,
    /// The symbol shown and the colour it was drawn in, so a recolour that
    /// changes nothing draws nothing.
    drawn_icon: Option<IconKey>,
}

/// `label` as the text of a cell: AppKit's, as the composed list's `Label`s are.
pub(super) fn set_up_label(label: &NSTextField) {
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    // An element itself, and not through its cell: a client then asks the
    // view which actions it has. AppKit forgets the role of a text field that
    // is told so (`AXUnknown`), so that is said too.
    label.setAccessibilityElement(true);
    // SAFETY: an AppKit constant.
    label.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
}

fn break_mode(truncation: Truncation, lines: u8) -> NSLineBreakMode {
    match truncation {
        _ if lines > 1 => NSLineBreakMode::ByWordWrapping,
        Truncation::Middle => NSLineBreakMode::ByTruncatingMiddle,
        Truncation::None => NSLineBreakMode::ByClipping,
        _ => NSLineBreakMode::ByTruncatingTail,
    }
}

fn alignment(align: TextAlign) -> NSTextAlignment {
    match align {
        TextAlign::Center => NSTextAlignment::Center,
        TextAlign::End => NSTextAlignment::Right,
        _ => NSTextAlignment::Left,
    }
}

impl AluCellView {
    /// Show `cell` (`None`: a placeholder, which shows nothing) of row
    /// `index`, whose id is `row`.
    pub(super) fn configure(
        &self,
        cell: Option<&TableCell>,
        row: Option<aluminium_core::protocol::RowId>,
        index: u32,
        (align, trailing): (TextAlign, Option<f64>),
        paint: &Rc<Paint>,
    ) {
        let ivars = self.ivars();
        ivars.shows.set((row, index));
        let (title, detail) = (&ivars.title, &ivars.detail);
        match cell {
            Some(cell) => {
                title.setStringValue(&NSString::from_str(&cell.text));
                detail.setStringValue(&NSString::from_str(&cell.detail));
                let font = if cell.digits {
                    &paint.title_digits
                } else {
                    &paint.title
                };
                title.setFont(Some(font));
                detail.setFont(Some(&paint.detail));
                title.setLineBreakMode(break_mode(cell.truncation, cell.text_lines));
                detail.setLineBreakMode(break_mode(cell.detail_truncation, cell.detail_lines));
                title.setMaximumNumberOfLines(cell.text_lines.max(1) as isize);
                detail.setMaximumNumberOfLines(cell.detail_lines.max(1) as isize);
                if let Some(c) = title.cell() {
                    c.setTruncatesLastVisibleLine(cell.text_lines > 1);
                }
                if let Some(c) = detail.cell() {
                    c.setTruncatesLastVisibleLine(cell.detail_lines > 1);
                }
                title.setAlignment(alignment(align));
                detail.setAlignment(alignment(align));
            }
            None => {
                title.setStringValue(&NSString::from_str(""));
                detail.setStringValue(&NSString::from_str(""));
            }
        }
        title.setHidden(cell.is_none_or(|c| c.text.is_empty()));
        detail.setHidden(cell.is_none_or(|c| c.detail.is_empty()));
        {
            let mut layout = ivars.layout.borrow_mut();
            layout.secondary =
                cell.is_some_and(|c| c.tone == aluminium_core::protocol::CellTone::Secondary);
            layout.cell = cell.cloned();
            layout.align = align;
            layout.trailing = trailing;
            layout.paint = Some(paint.clone());
        }
        tint_icon(self);
        self.setNeedsLayout(true);
        self.place();
        // The accessibility label of a cell is its title; its help, the
        // detail.
        self.setAccessibilityLabel(cell.map(|c| NSString::from_str(&c.text)).as_deref());
    }

    /// Lay the icon and text out in the bounds.
    pub(super) fn place(&self) {
        let ivars = self.ivars();
        let layout = ivars.layout.borrow();
        let (Some(paint), bounds) = (layout.paint.clone(), self.bounds()) else {
            return;
        };
        let Some(cell) = layout.cell.as_ref() else {
            ivars.icon.setHidden(true);
            return;
        };
        let (w, h) = (bounds.size.width, bounds.size.height);
        if cell
            .hosted
            .is_some_and(|hosted| hosted.placement == HostedPlacement::Fill)
        {
            // The hosted view is the whole cell.
            ivars.icon.setHidden(true);
            ivars.title.setHidden(true);
            ivars.detail.setHidden(true);
            return;
        }
        let mut left = paint.lead;
        let mut right = w - layout.trailing.unwrap_or(paint.pad);
        if let Some(hosted) = cell.hosted {
            if hosted.width > 0.0 {
                right -= f64::from(hosted.width) + paint.gap;
            }
        }
        let has_icon = cell.icon.is_some();
        ivars.icon.setHidden(!has_icon);
        if has_icon {
            let size = paint.icon.round();
            let y = ((h - size) / 2.0).round();
            ivars.icon.setFrame(NSRect::new(
                NSPoint::new(left.round(), y),
                NSSize::new(size, size),
            ));
            left += size + paint.gap;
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
            ivars.title.setFrame(NSRect::new(
                NSPoint::new(left, y),
                NSSize::new(width, title_h),
            ));
            y += title_h;
        }
        if detail_h > 0.0 {
            ivars.detail.setFrame(NSRect::new(
                NSPoint::new(left, y),
                NSSize::new(width, detail_h),
            ));
        }
    }
}

/// What an icon was drawn for: the symbol, the tint, the appearance and
/// the backing scale.
type IconKey = (String, usize, usize, u64);

/// Draw the cell's icon in its tint, if either changed: as a composed
/// row's `Image` draws it (`image.rs`), so the two lists look the same
/// (`lists-pair`). The symbol is rendered at the point size that fills the
/// row's icon box, in the tint resolved under the cell's appearance, at
/// the window's backing scale, and the layer shows it centred and
/// unscaled.
pub(super) fn tint_icon(view: &AluCellView) {
    let ivars = view.ivars();
    let mut layout = ivars.layout.borrow_mut();
    let Some(layer) = super::super::image::backing_layer(&ivars.icon) else {
        return;
    };
    let name = match layout.cell.as_ref().and_then(|c| c.icon.as_ref()) {
        Some(TableIcon::Icon(icon)) => super::super::icons::sf_symbol(*icon).map(str::to_string),
        Some(TableIcon::Symbol(name)) => Some(name.clone()),
        _ => None,
    };
    let Some(name) = name else {
        layout.drawn_icon = None;
        // SAFETY: `contents` accepts nil.
        let _: () = unsafe { msg_send![&*layer, setContents: Option::<&AnyObject>::None] };
        return;
    };
    let tint = layout.icon_tint.clone().unwrap_or_else(NSColor::labelColor);
    let scale = view.window().map_or(2.0, |w| w.backingScaleFactor());
    // The tint is resolved under the cell's appearance: a system colour is
    // the same object in light and dark.
    let appearance = Retained::as_ptr(&view.effectiveAppearance()) as usize;
    let key = (
        name.clone(),
        Retained::as_ptr(&tint) as usize,
        appearance,
        scale.to_bits(),
    );
    if layout.drawn_icon.as_ref() == Some(&key) {
        return;
    }
    let size = layout
        .paint
        .as_ref()
        .map_or(16.0, |p| p.icon.round())
        .min(super::super::icons::ROW_ICON_BOX);
    let image = super::super::color::with_appearance_of(view, || {
        let color = tint
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
            .unwrap_or_else(|| tint.clone());
        super::super::image::fitted_symbol(&name, NSSize::new(size, size), &color)
    });
    match image {
        Some(image) => {
            let contents_scale = image.recommendedLayerContentsScale(scale);
            let contents = image.layerContentsForContentsScale(contents_scale);
            // SAFETY: `contentsGravity` is a copied NSString property,
            // `contentsScale` a CGFloat, and `contents` takes the object
            // `layerContentsForContentsScale:` returns.
            unsafe {
                let _: () = msg_send![&*layer, setContentsGravity: ns_string!("center")];
                let _: () = msg_send![&*layer, setContentsScale: contents_scale];
                let _: () = msg_send![&*layer, setContents: &*contents];
            }
        }
        None => {
            // SAFETY: `contents` accepts nil.
            let _: () = unsafe { msg_send![&*layer, setContents: Option::<&AnyObject>::None] };
        }
    }
    layout.drawn_icon = Some(key);
}
