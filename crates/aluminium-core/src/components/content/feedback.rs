//! `EmptyState`, `Banner` and `ProgressView`.

use super::form::scoped;
use super::slot::{bound_text, tagged, tags, Bound};
use super::style;
use crate::protocol::{ButtonStyle, ControlSize, TextAlign};
use crate::reactive::memo;
use crate::style::{Align, Justify};
use crate::theme::{
    use_theme, Color, ColorToken, ComponentStyle, ControlState, Insets, Length, Platform, Space,
    TextRole, Theme,
};
use crate::view::{
    Button, Column, Dyn, ElementBuilder, Image, ProgressBar, Row, Surface, Text, View,
};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// EmptyState

/// The props of an [`EmptyState`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct EmptyStateProps {
    /// What is empty: "No Contacts".
    pub title: String,
    /// What to do about it.
    pub message: Option<String>,
    /// A symbol name for the platform's icon set (an SF Symbol on macOS).
    /// The semantic `Icon` vocabulary replaces it in WS-1 Phase D; until
    /// then other platforms draw nothing for it.
    pub icon: Option<String>,
    /// The title of the primary action's button.
    pub action: Option<String>,
}

/// What a view shows when it has nothing to show: an icon, a title, a
/// message and a primary action, centred in the space it is given.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::EmptyState;
/// let empty: View = EmptyState::new("No Contacts")
///     .message("Contacts you add appear here.")
///     .action("New Contact", || {})
///     .into();
/// ```
#[derive(Clone)]
pub struct EmptyState {
    /// The empty state's props.
    pub props: EmptyStateProps,
    /// The `action` event.
    pub on_action: Option<Rc<dyn Fn()>>,
}

impl EmptyState {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            props: EmptyStateProps {
                title: title.into(),
                ..EmptyStateProps::default()
            },
            on_action: None,
        }
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.props.message = Some(message.into());
        self
    }

    /// A platform symbol name (see [`EmptyStateProps::icon`]).
    pub fn icon(mut self, symbol: impl Into<String>) -> Self {
        self.props.icon = Some(symbol.into());
        self
    }

    /// The primary action: a button titled `title` that calls `on_action`.
    pub fn action(mut self, title: impl Into<String>, on_action: impl Fn() + 'static) -> Self {
        self.props.action = Some(title.into());
        self.on_action = Some(Rc::new(on_action));
        self
    }
}

impl From<EmptyState> for View {
    fn from(empty: EmptyState) -> View {
        let EmptyState { props, on_action } = empty;
        let mut column = Column::new()
            .grow()
            // Centred in the space it is given, however small: a zero floor
            // instead of the content's height.
            .min_height(0.0)
            .padding(Space::Group)
            .gap(Space::Related)
            .justify(Justify::Center)
            .align(Align::Center);
        if let Some(icon) = props.icon {
            column = column.child(scoped(move || {
                let theme = use_theme();
                // The icon is twice the large title's size: it reads as
                // an illustration, and follows the type ramp.
                let size = memo(move || theme.type_style(TextRole::LargeTitle).size * 2.0);
                Dyn::new(move || {
                    Image::symbol(icon.clone())
                        .tint(ColorToken::TertiaryLabel)
                        .width(size.get())
                        .height(size.get())
                        .into()
                })
                .into()
            }));
        }
        column = column.child(tagged(
            Text::new(props.title)
                .text_style(TextRole::Title2)
                .align_text(TextAlign::Center),
            tags::EMPTY_TITLE,
        ));
        if let Some(message) = props.message {
            column = column.child(tagged(
                Text::new(message)
                    .color(ColorToken::SecondaryLabel)
                    .align_text(TextAlign::Center)
                    .wrap(),
                tags::EMPTY_MESSAGE,
            ));
        }
        if let (Some(title), Some(on_action)) = (props.action, on_action) {
            column = column.child(tagged(
                Button::new(title).on_click(move || on_action()),
                tags::EMPTY_ACTION,
            ));
        }
        column.into()
    }
}

// ---------------------------------------------------------------------------
// Banner

/// How serious a [`Banner`]'s message is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Severity {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl Severity {
    /// The colour token for this severity: a banner's border and icon.
    pub const fn color(self) -> ColorToken {
        match self {
            Severity::Info => ColorToken::Info,
            Severity::Success => ColorToken::Success,
            Severity::Warning => ColorToken::Warning,
            Severity::Error => ColorToken::Danger,
        }
    }

    /// The subtle background token for this severity: a banner's fill.
    pub const fn background(self) -> ColorToken {
        match self {
            Severity::Info => ColorToken::InfoBackground,
            Severity::Success => ColorToken::SuccessBackground,
            Severity::Warning => ColorToken::WarningBackground,
            Severity::Error => ColorToken::DangerBackground,
        }
    }
}

/// The props of a [`Banner`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct BannerProps {
    pub severity: Severity,
    pub title: String,
    pub message: Option<String>,
    /// A platform symbol name (see [`EmptyStateProps::icon`]).
    pub icon: Option<String>,
    /// The title of the action's button.
    pub action: Option<String>,
    /// The title of the dismiss button, shown when there is an
    /// `on_dismiss` handler. Apps localise it. Under the
    /// [`InfoBar`](crate::theme::BannerAnatomy::InfoBar) anatomy it names
    /// the close glyph.
    pub dismiss_title: String,
    /// A test identifier: the dismiss control's is `<id>.dismiss`, in
    /// every anatomy.
    pub test_id: Option<String>,
    /// What assistive technology announces as the banner's severity, as
    /// the group's description under the
    /// [`InfoBar`](crate::theme::BannerAnatomy::InfoBar) anatomy, whose
    /// colour and glyph carry it otherwise: `None` for the severity's
    /// English name ([`Severity::name`]). Apps localise it.
    pub severity_label: Option<String>,
}

/// A persistent inline message with a severity, an optional action and an
/// optional dismiss button. The app owns its visibility: hide it from
/// `on_dismiss` (for example with [`show`](crate::view::show)).
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{Banner, Severity};
/// let open = signal(true);
/// let banner = show(
///     move || open.get(),
///     move || {
///         Banner::new(Severity::Warning, "You're offline")
///             .message("Changes are saved on this Mac until you reconnect.")
///             .on_dismiss(move || open.set(false))
///             .into()
///     },
/// );
/// # let _ = banner;
/// ```
#[derive(Clone)]
pub struct Banner {
    /// The banner's props.
    pub props: BannerProps,
    /// The `action` event.
    pub on_action: Option<Rc<dyn Fn()>>,
    /// The `dismiss` event.
    pub on_dismiss: Option<Rc<dyn Fn()>>,
}

impl Banner {
    pub fn new(severity: Severity, title: impl Into<String>) -> Self {
        Self {
            props: BannerProps {
                severity,
                title: title.into(),
                message: None,
                icon: None,
                action: None,
                dismiss_title: "Dismiss".to_string(),
                test_id: None,
                severity_label: None,
            },
            on_action: None,
            on_dismiss: None,
        }
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.props.message = Some(message.into());
        self
    }

    /// A platform symbol name, tinted with the severity colour.
    pub fn icon(mut self, symbol: impl Into<String>) -> Self {
        self.props.icon = Some(symbol.into());
        self
    }

    /// An action: a button titled `title` that calls `on_action`.
    pub fn action(mut self, title: impl Into<String>, on_action: impl Fn() + 'static) -> Self {
        self.props.action = Some(title.into());
        self.on_action = Some(Rc::new(on_action));
        self
    }

    /// Show a dismiss button that calls `on_dismiss`.
    pub fn on_dismiss(mut self, on_dismiss: impl Fn() + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(on_dismiss));
        self
    }

    /// A test identifier for the banner's parts (see
    /// [`BannerProps::test_id`]).
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.props.test_id = Some(id.into());
        self
    }

    /// What assistive technology announces as the severity (see
    /// [`BannerProps::severity_label`]).
    pub fn severity_label(mut self, label: impl Into<String>) -> Self {
        self.props.severity_label = Some(label.into());
        self
    }

    /// The dismiss button's title ("Dismiss" by default).
    pub fn dismiss_title(mut self, title: impl Into<String>) -> Self {
        self.props.dismiss_title = title.into();
        self
    }
}

impl Severity {
    /// The severity's English name, which a banner's group announces
    /// under the [`InfoBar`](crate::theme::BannerAnatomy::InfoBar)
    /// anatomy unless the app gives its own
    /// ([`Banner::severity_label`]): WinUI's InfoBar names its severity
    /// the same way.
    pub const fn name(self) -> &'static str {
        match self {
            Severity::Info => "Information",
            Severity::Success => "Success",
            Severity::Warning => "Warning",
            Severity::Error => "Error",
        }
    }

    /// The glyph an [`InfoBar`](crate::theme::BannerAnatomy::InfoBar)
    /// banner shows for this severity.
    pub const fn icon(self) -> crate::protocol::Icon {
        use crate::protocol::Icon;
        match self {
            Severity::Info => Icon::Info,
            Severity::Success => Icon::Success,
            Severity::Warning => Icon::Warning,
            Severity::Error => Icon::Error,
        }
    }
}

impl From<Banner> for View {
    fn from(banner: Banner) -> View {
        // The theme's anatomy, followed live: a kit switched at run time
        // (the theme playground's) rebuilds the banner in its anatomy, and
        // only a change of anatomy does (review r1 minor).
        // Read where the banner mounts, so a banner built outside a
        // `ThemeScope` takes the scope's theme.
        scoped(move || {
            let theme = use_theme();
            let anatomy = memo(move || theme.with(|t| t.components.banner_anatomy));
            Dyn::new(move || match anatomy.get() {
                crate::theme::BannerAnatomy::InfoBar => info_bar(banner.clone()),
                _ => standard_banner(banner.clone()),
            })
            .into()
        })
    }
}

/// `button` with the test id `<id>.dismiss` when the banner has one.
fn with_test_id(button: Button, id: Option<&str>) -> Button {
    match id {
        Some(id) => button.test_id(format!("{id}.dismiss")),
        None => button,
    }
}

/// [`BannerAnatomy::Standard`](crate::theme::BannerAnatomy::Standard).
fn standard_banner(banner: Banner) -> View {
    let Banner {
        props,
        on_action,
        on_dismiss,
    } = banner;
    let severity = props.severity.color();
    let mut row = Row::new().align(Align::Center).gap(Space::Control);
    if let Some(icon) = props.icon {
        row = row.child(Image::symbol(icon).tint(severity));
    }
    let mut text = Column::new()
        .grow()
        .gap(Space::Xxs)
        .child(Text::new(props.title.clone()).text_style(TextRole::Headline));
    if let Some(message) = props.message {
        text = text.child(Text::new(message).text_style(TextRole::Callout).wrap());
    }
    row = row.child(text);
    if let (Some(title), Some(on_action)) = (props.action, on_action) {
        row = row.child(tagged(
            Button::new(title).on_click(move || on_action()),
            tags::BANNER_ACTION,
        ));
    }
    if let Some(on_dismiss) = on_dismiss {
        row = row.child(tagged(
            with_test_id(
                Button::new(props.dismiss_title)
                    .button_style(ButtonStyle::Plain)
                    .on_click(move || on_dismiss()),
                props.test_id.as_deref(),
            ),
            tags::BANNER_DISMISS,
        ));
    }
    let surface = Surface::new()
        .padding(Insets::ROW)
        .a11y_label(props.title)
        .child(row);
    // The theme's banner, filled and bordered in the severity's colours.
    let background = props.severity.background();
    let tinted = move |t: &Theme| banner_style(t, background, severity);
    tagged(
        style::paint_with(surface, tinted, || ControlState::Rest),
        tags::BANNER,
    )
    .into()
}

/// The theme's banner in a severity's colours. Its corners are at most a
/// one-line control's, so that a kit's capsules (Sorbet's 999) do not curve
/// into the first and last lines of a message several lines tall. macOS
/// keeps what it drew, and so does a theme that gives banners a radius in
/// points.
fn banner_style(t: &Theme, background: ColorToken, border: ColorToken) -> ComponentStyle {
    let mut style = style::content_styles(t).banner;
    style.rest.background = Some(Color::Token(background));
    style.rest.border = Some(Color::Token(border));
    if t.idiom.platform != Platform::MacOS {
        let height = t.metrics.control_height(ControlSize::Regular);
        style.rest.radius = style.rest.radius.map(|r| match r {
            Length::Points(_) => r,
            // Half its height, a capsule's.
            r => Length::Points(r.resolve(t).min(height / 2.0)),
        });
    }
    style
}

/// [`BannerAnatomy::InfoBar`](crate::theme::BannerAnatomy::InfoBar):
/// WinUI's `InfoBar`.
fn info_bar(banner: Banner) -> View {
    let Banner {
        props,
        on_action,
        on_dismiss,
    } = banner;
    let severity = props.severity.color();
    let theme = use_theme();
    // The glyph is the height of the title's line, as InfoBar's 16px icon
    // beside its 20px line.
    let body = crate::reactive::untrack(|| theme.type_style(TextRole::Body));
    let glyph_size = body.size + 2.0; // InfoBar's 16px icon beside 14px text: no token
    let target = crate::reactive::untrack(|| theme.with(|t| t.layout.min_hit_target));
    let mut row = Row::new().align(Align::Start).gap(Space::Control);
    let glyph: View = match props.icon {
        Some(icon) => Image::symbol(icon)
            .tint(severity)
            .width(glyph_size)
            .height(glyph_size)
            .into(),
        None => crate::view::icons::icon(props.severity.icon())
            .size(glyph_size)
            .color(severity)
            .into(),
    };
    // Centred on the title's line.
    row = row.child(tagged(
        Surface::new()
            .a11y_hidden(true)
            .min_height(body.line_height)
            .justify(Justify::Center)
            .child(glyph),
        tags::BANNER_ICON,
    ));
    // A semibold title over a regular message.
    let mut text = Column::new().grow().gap(Space::Xxs).child(
        Text::new(props.title.clone())
            .text_style(TextRole::Headline)
            .wrap(),
    );
    if let Some(message) = props.message {
        text = text.child(Text::new(message).text_style(TextRole::Body).wrap());
    }
    row = row.child(text);
    if let (Some(title), Some(on_action)) = (props.action, on_action) {
        row = row.child(tagged(
            Button::new(title).on_click(move || on_action()),
            tags::BANNER_ACTION,
        ));
    }
    if let Some(on_dismiss) = on_dismiss {
        let close = Surface::new()
            .a11y_role(crate::protocol::AccessibilityRole::Button)
            .a11y_label(props.dismiss_title.clone())
            .tooltip(props.dismiss_title)
            .min_width(target)
            .min_height(target)
            .align(Align::Center)
            .justify(Justify::Center)
            .on_click(move || on_dismiss())
            .child(
                crate::view::icons::icon(crate::protocol::Icon::Close)
                    .size(glyph_size)
                    .color(ColorToken::Label),
            );
        let close = match &props.test_id {
            Some(id) => close.test_id(format!("{id}.dismiss")),
            None => close,
        };
        let mut close = tagged(close, tags::BANNER_DISMISS);
        // Pulled up to the title's line by half what the target is taller.
        close.el_mut().style.margin.top = (body.line_height - target).min(0.0) / 2.0;
        row = row.child(close);
    }
    // The severity reaches assistive technology as the group's
    // description: its colour and glyph are hidden (review r1 #7).
    let severity_label = props
        .severity_label
        .unwrap_or_else(|| props.severity.name().to_string());
    let surface = Surface::new()
        .padding(Insets::ROW)
        .a11y_label(props.title)
        .a11y_help(severity_label)
        .child(row);
    // Filled in the severity's background, edged with the card stroke as
    // InfoBar is; the glyph carries the severity.
    let background = props.severity.background();
    let tinted = move |t: &Theme| banner_style(t, background, ColorToken::GroupBorder);
    tagged(
        style::paint_with(surface, tinted, || ControlState::Rest),
        tags::BANNER,
    )
    .into()
}

// ---------------------------------------------------------------------------
// ProgressView

/// The props of a [`ProgressView`]: plain data (rule 10).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ProgressViewProps {
    /// What is in progress, shown above the bar and as its accessible name.
    pub label: Option<String>,
    /// The value range (`0.0..=1.0` by default).
    pub min: f64,
    pub max: f64,
    /// The current value, a number or a signal; `None` is indeterminate.
    pub value: Option<Bound<f64>>,
    /// Text for the current value, shown at the trailing end of the label.
    pub value_label: Option<Bound<String>>,
}

impl Default for ProgressViewProps {
    fn default() -> Self {
        Self {
            label: None,
            min: 0.0,
            max: 1.0,
            value: None,
            value_label: None,
        }
    }
}

/// Progress, determinate or not, inline (a bar) or labelled (a label and
/// an optional value above the bar).
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::ProgressView;
/// let done = signal(0.25);
/// let progress: View = ProgressView::new(done)
///     .label("Downloading")
///     .value_label_with(move || format!("{:.0}%", done.get() * 100.0))
///     .into();
/// ```
#[derive(Clone)]
pub struct ProgressView {
    /// The view's props.
    pub props: ProgressViewProps,
    /// A Rust adapter for the value (see [`ProgressView::tracking`]). When
    /// set it replaces `props.value`.
    pub value_with: Option<Rc<dyn Fn() -> f64>>,
    /// A Rust adapter for the value text (see
    /// [`ProgressView::value_label_with`]). When set it replaces
    /// `props.value_label`.
    pub value_label_with: Option<Rc<dyn Fn() -> String>>,
}

impl ProgressView {
    /// Determinate progress at `value`: a number, or a `Signal<f64>`.
    pub fn new(value: impl Into<Bound<f64>>) -> Self {
        Self {
            props: ProgressViewProps {
                value: Some(value.into()),
                ..ProgressViewProps::default()
            },
            value_with: None,
            value_label_with: None,
        }
    }

    /// Determinate progress computed from app state, re-run when what it
    /// reads changes: a Rust adapter over [`ProgressViewProps::value`].
    pub fn tracking(value: impl Fn() -> f64 + 'static) -> Self {
        Self {
            value_with: Some(Rc::new(value)),
            ..Self::indeterminate()
        }
    }

    /// Progress with no known value.
    pub fn indeterminate() -> Self {
        Self {
            props: ProgressViewProps::default(),
            value_with: None,
            value_label_with: None,
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.props.label = Some(label.into());
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.props.min = min;
        self.props.max = max;
        self
    }

    /// Text for the current value: a string or a `Signal<String>`.
    pub fn value_label(mut self, text: impl Into<Bound<String>>) -> Self {
        self.props.value_label = Some(text.into());
        self.value_label_with = None;
        self
    }

    /// Text for the current value, computed from app state: a Rust adapter
    /// over [`ProgressViewProps::value_label`].
    pub fn value_label_with(mut self, text: impl Fn() -> String + 'static) -> Self {
        self.value_label_with = Some(Rc::new(text));
        self
    }
}

impl From<ProgressView> for View {
    fn from(progress: ProgressView) -> View {
        let ProgressView {
            props,
            value_with,
            value_label_with,
        } = progress;
        let mut bar = ProgressBar::new().range(props.min, props.max);
        let value = value_with.or_else(|| props.value.as_ref().map(Bound::reader));
        bar = match value {
            Some(value) => bar.value(move || value()),
            None => bar.indeterminate(|| true),
        };
        if let Some(label) = &props.label {
            bar = bar.a11y_label(label.clone());
        }
        let bar = tagged(bar, tags::PROGRESS_BAR);
        let has_value_label = value_label_with.is_some() || props.value_label.is_some();
        if props.label.is_none() && !has_value_label {
            return bar.into();
        }
        let mut heading = Row::new().gap(Space::Control);
        if let Some(label) = props.label {
            heading = heading.child(tagged(Text::new(label).grow(), tags::PROGRESS_LABEL));
        }
        if has_value_label {
            let text = bound_text(props.value_label.as_ref(), value_label_with.as_ref());
            heading = heading.child(
                text.text_style(TextRole::Callout)
                    .color(ColorToken::SecondaryLabel),
            );
        }
        // The label's text, not its frame, starts at the bar's edge, and
        // the value's text ends at its end.
        crate::components::layout::aligning_visible_edges(
            Column::new()
                .gap(Space::Related)
                .child(heading)
                .child(bar)
                .into(),
        )
    }
}
