//! [`CellGrid`]: a terminal's grid of character cells (`WAVE6.md` §6).

use super::{Column, Element, ElementBuilder, ElementKind, IntoReactive, Menu, MenuItem, Reactive};
use super::{DynView, GivenWidth, ScopedControl, ScopedView, Scroll, Text, View, ViewNode};
use crate::cells::grid::{cell_style, Config, GridCore};
use crate::cells::options::*;
use crate::cells::{CellGridHandle, CopyKey, TabKey};
use crate::protocol::{CellInput, FontFamily, PointerMask, Prop, Shortcut, TextMeasurer};
use crate::reactive::{effect, signal, untrack};
use crate::style::{Align, Dim, Style};
use std::rc::{Rc, Weak};

/// A grid of character cells with a history above it, which reports what
/// the user types: the screen of a terminal, or of any program that
/// addresses its output by row and column. It does not parse escape
/// sequences or run a process; the app's own emulator writes the cells
/// through the [`CellGridHandle`] it shows.
///
/// ```
/// use aluminium_core::prelude::*;
///
/// fn console() -> View {
///     let console = CellGridHandle::new();
///     let sender = console.sender(); // Send + Sync: give it to the reader thread
///     std::thread::spawn(move || {
///         sender.update(|frame| {
///             frame.put(0, 0, "$ cargo test", CellStyle::new().foreground(Ansi::Green).bold());
///             frame.cursor(Some(CellCursor::new(0, 12)));
///         });
///     });
///     CellGrid::new(&console)
///         .label("build-01 console")
///         .on_input(|input| println!("{input:?}"))
///         .into()
/// }
/// ```
///
/// Every behaviour has a default and an override (§6.3): typing is on
/// when there is an [`on_input`](Self::on_input); the grid fits as many
/// whole cells as its frame holds and reports them with
/// [`on_resize`](Self::on_resize); the history keeps 10,000 lines; the view
/// stays on what the user reads while output arrives below; drag selects;
/// Ctrl-C copies while there is a selection on Windows and Linux; Tab goes
/// to the program; new output is read to screen readers, at most five lines
/// a second.
///
/// On a backend without
/// [`Capabilities::cell_grid`](crate::Capabilities::cell_grid) it is
/// composed from a read-only scroll view of one monospaced label per line,
/// in one colour, and input is not reported.
pub struct CellGrid {
    el: Box<Element>,
    handle: CellGridHandle,
    config: Config,
    on_clear: Option<Rc<dyn Fn()>>,
    native: bool,
}

impl CellGrid {
    /// A grid showing `handle`'s screen.
    pub fn new(handle: &CellGridHandle) -> Self {
        // Only for `on_input`'s warning: the view decides when it is
        // mounted, in the host it is mounted in (it may be built outside
        // any).
        let native = crate::runtime::with_current_host(|host, _, _| host.capabilities().cell_grid)
            .unwrap_or(true);
        let mut el = Box::new(Element::new(ElementKind::CellGrid));
        el.interaction.focus_handle = Some(handle.0.focus.clone());
        CellGrid {
            el,
            handle: handle.clone(),
            config: Config::default(),
            on_clear: None,
            native,
        }
    }

    /// The accessible name, which screen readers say with the `Terminal`
    /// role.
    pub fn label(mut self, label: impl IntoReactive<String>) -> Self {
        self.el.push_reactive(label, Prop::AccessibilityLabel);
        self
    }

    /// Run `f` with each thing the user types, pastes or does with the
    /// pointer (with [`CellMouse::Report`]), for the app to encode for its
    /// program. With one, the grid takes keys unless
    /// [`mode(ReadOnly)`](Self::mode) says otherwise.
    pub fn on_input(mut self, f: impl Fn(CellInput) + 'static) -> Self {
        if !self.native && cfg!(debug_assertions) {
            warn_once(
                "aluminium: a cell grid's input is not reported without `Capabilities::cell_grid`",
            );
        }
        self.config.on_input = Some(Rc::new(f));
        self
    }

    /// Run `f` when the number of cells that fit changes (and once when the
    /// grid is first placed). Not run for a [`GridSize::Fixed`] grid.
    pub fn on_resize(mut self, f: impl Fn(GridDimensions) + 'static) -> Self {
        self.config.on_resize = Some(Rc::new(f));
        self
    }

    /// Run `f` when the user chose Clear in the grid's own menu, once its
    /// screen and history are empty. An app whose emulator keeps a screen
    /// of its own empties that here and writes a whole frame: a partial one
    /// would leave the rest of the grid empty. Clearing the grid from code
    /// does not run it.
    pub fn on_clear(mut self, f: impl Fn() + 'static) -> Self {
        self.on_clear = Some(Rc::new(f));
        self
    }

    /// Whether the grid takes text and keys. By default it does when it
    /// has an [`on_input`](Self::on_input); read-only, keys go on to the
    /// window, its default button and its menus.
    pub fn mode(mut self, mode: GridMode) -> Self {
        self.config.options.mode = Some(mode);
        self
    }

    /// [`GridSize::Fit`] (the default): as many whole cells as fit, the
    /// rest padding. [`GridSize::Fixed`]: that many cells, the widget's
    /// natural size.
    pub fn size(mut self, size: GridSize) -> Self {
        self.config.options.size = size;
        self
    }

    /// The text size in points; the platform's body size by default.
    pub fn font_size(mut self, size: f32) -> Self {
        self.config.options.font_size = (size.is_finite() && size > 0.0).then_some(size);
        self
    }

    /// The font: monospaced families only (`Mono`, or a registered family
    /// the app knows is monospaced). `System` and `MonoDigits` are refused
    /// with a warning, keeping `Mono`.
    pub fn font(mut self, family: FontFamily) -> Self {
        match family {
            FontFamily::System | FontFamily::MonoDigits => {
                if cfg!(debug_assertions) {
                    warn_once("aluminium: a cell grid takes only monospaced fonts; keeping Mono");
                }
            }
            family => self.config.options.font = family,
        }
        self
    }

    /// Line height as a multiple of the font's natural one (1.0 by
    /// default, so box drawing joins).
    pub fn line_height(mut self, multiple: f32) -> Self {
        self.config.options.line_height =
            (multiple.is_finite() && multiple > 0.0).then_some(multiple);
        self
    }

    /// The 16 ANSI colours, replacing the theme's. Shown as given.
    pub fn palette(mut self, palette: TerminalPalette) -> Self {
        self.config.options.palette = Some(palette);
        self
    }

    /// [`MinimumContrast::AsGiven`] (the default) shows the program's
    /// colours as sent; `AtLeast(4.5)` moves each foreground along its
    /// lightness until it reads on its background.
    pub fn minimum_contrast(mut self, minimum: MinimumContrast) -> Self {
        self.config.options.minimum_contrast = minimum;
        self
    }

    /// How many lines the history keeps: 10,000 by default.
    pub fn history(mut self, history: History) -> Self {
        self.config.options.history = history;
        self
    }

    /// Where the view goes when output arrives while the user has scrolled
    /// up: it stays by default ([`Follow::WhenAtEnd`]).
    pub fn follow(mut self, follow: Follow) -> Self {
        self.config.options.follow = follow;
        self
    }

    /// Whether typing while scrolled up returns to the end (it does by
    /// default).
    pub fn scroll_on_input(mut self, scroll: bool) -> Self {
        self.config.options.scroll_on_input = scroll;
        self
    }

    /// Whether the cursor blinks: at the platform's rate, and steady under
    /// reduced motion, by default.
    pub fn cursor_blink(mut self, blink: CursorBlink) -> Self {
        self.config.options.cursor_blink = blink;
        self
    }

    /// What the pointer does: [`CellMouse::Select`] (the default) selects
    /// by dragging; [`CellMouse::Report`] reports it as input, for a program
    /// that asked for the mouse. Takes a signal, so the app follows its
    /// program. Shift-drag always selects.
    pub fn mouse(mut self, mouse: impl IntoReactive<CellMouse>) -> Self {
        self.config.mouse = Some(match mouse.into_reactive() {
            Reactive::Static(m) => Rc::new(move || m),
            Reactive::Dynamic(f) => f,
        });
        self
    }

    /// The characters that end a word for a double click (spaces, brackets,
    /// quotes and common punctuation by default).
    pub fn word_separators(mut self, separators: impl Into<String>) -> Self {
        self.config.options.word_separators = separators.into();
        self
    }

    /// Whether the user can select text (they can by default).
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.config.options.selectable = selectable;
        self
    }

    /// Copy what the user selects as they select it (off by default).
    pub fn copy_on_select(mut self, copy: bool) -> Self {
        self.config.options.copy_on_select = copy;
        self
    }

    /// Who gets Ctrl-C on Windows and Linux: a copy while there is a
    /// selection by default.
    pub fn copy_key(mut self, key: CopyKey) -> Self {
        self.config.options.copy_key = key;
        self
    }

    /// Whether Option on macOS types the layout's characters (the default)
    /// or is Meta.
    pub fn option_key(mut self, key: OptionKey) -> Self {
        self.config.options.option_key = key;
        self
    }

    /// Whether Tab goes to the program (the default) or moves the focus.
    /// Ctrl-Tab always moves it.
    pub fn tab_key(mut self, key: TabKey) -> Self {
        self.config.options.tab_key = key;
        self
    }

    /// The grid's own context menu instead of Copy, Paste, Select All,
    /// Clear.
    pub fn context_menu(mut self, menu: impl Fn() -> Menu + 'static) -> Self {
        self.config.options.menu = GridMenu::Custom(Rc::new(menu));
        self
    }

    /// No context menu at all.
    pub fn no_context_menu(mut self) -> Self {
        self.config.options.menu = GridMenu::None;
        self
    }

    /// Whether new output is read to screen readers ([`Announce::Output`],
    /// the default) or not.
    pub fn announce(mut self, announce: Announce) -> Self {
        self.config.options.announce = announce;
        self
    }

    /// Shortcuts the window keeps while the grid has focus, ahead of the
    /// grid's own clipboard keys (§6.4 step 3).
    pub fn pass_through(mut self, shortcuts: impl IntoIterator<Item = Shortcut>) -> Self {
        self.config.options.pass_through = shortcuts.into_iter().collect();
        self
    }
}
element_builder!(CellGrid);
style_methods!(CellGrid);

/// Warn once per message in a debug build.
fn warn_once(message: &'static str) {
    thread_local! {
        static WARNED: std::cell::RefCell<std::collections::HashSet<&'static str>> =
            Default::default();
    }
    if WARNED.with(|w| w.borrow_mut().insert(message)) {
        eprintln!("{message}");
    }
}

/// The standard context menu.
fn standard_menu(
    core: Weak<GridCore>,
    interactive: bool,
    selectable: bool,
    on_clear: Option<Rc<dyn Fn()>>,
) -> Menu {
    let handle = move || core.upgrade().map(CellGridHandle);
    let (copy, paste, all, clear) = (handle.clone(), handle.clone(), handle.clone(), handle);
    let mut menu = Menu::new("").item(MenuItem::new("Copy", move || {
        if let Some(h) = copy() {
            h.copy();
        }
    }));
    if interactive {
        menu = menu.item(MenuItem::new("Paste", move || {
            if let Some(h) = paste() {
                h.0.focus
                    .emit(|id| crate::protocol::Mutation::PasteCells { id });
            }
        }));
    }
    menu = menu.separator();
    // A grid that can't be selected has no Select All.
    if selectable {
        menu = menu.item(MenuItem::new("Select All", move || {
            if let Some(h) = all() {
                h.select_all();
            }
        }));
    }
    menu.item(MenuItem::new("Clear", move || {
        if let Some(h) = clear() {
            h.update(|frame| {
                frame.clear_all();
                frame.clear_history();
            });
            if let Some(on_clear) = &on_clear {
                on_clear();
            }
        }
    }))
}

impl From<CellGrid> for View {
    /// The view owns its grid: until it is mounted the view value holds
    /// it (a handle made in the view and dropped there, as the example
    /// above has it, would otherwise be gone), and once mounted the node's
    /// own scope does, so the grid is freed when that node is disposed,
    /// natively and in the fallback.
    ///
    /// A handle has one live view: one mounted while another is shown
    /// [waits](CellGridHandle#one-live-view) for it to go.
    fn from(grid: CellGrid) -> View {
        let width = grid.el.style.width;
        View {
            place: None,
            node: ViewNode::Scoped(ScopedView {
                told: None,
                shape: crate::view::ViewShape::Unknown,
                build: Box::new(move || {
                    let core = grid.handle.0.clone();
                    let view = core.new_view();
                    let keep = core.clone();
                    crate::reactive::on_cleanup(move || keep.release_view(view));
                    if core.claim_view(view) {
                        return build(grid);
                    }
                    waiting(grid, core, view)
                }),
                scope: None,
                // Declared as a control, so a container's style edit (a
                // grid cell, a stacked row) reaches what it builds: the
                // grid, or a waiting view's hidden placeholder, which
                // then takes no slot at all.
                control: Some((
                    ScopedControl::Kind(ElementKind::CellGrid),
                    GivenWidth::App(width),
                )),
                inline: None,
            }),
        }
    }
}

/// A view of a handle another view already shows. It waits, empty and
/// inert: no grid widget, no focus, no input, nothing for assistive
/// clients, and no room whatever style the app gave it (only its test id
/// is kept). The
/// live view's callbacks, binding and state are not touched. When the live
/// view goes, the oldest waiter still mounted takes over in the same
/// update and builds the grid, with its own style, and with the focus if
/// the live view had it. One still waiting once its update settled
/// is warned about.
fn waiting(grid: CellGrid, core: Rc<GridCore>, view: u64) -> View {
    let take_over = signal(false);
    core.wait_for_view(view, take_over);
    let weak = Rc::downgrade(&core);
    let check = move || {
        if let Some(core) = weak.upgrade() {
            if core.is_waiting(view) {
                core.warn_waiting();
            }
        }
    };
    // Once the update settles: a handoff in the same update is no reason
    // to warn. Checked now when no core can run it later.
    let later = check.clone();
    if crate::runtime::spawn_local(async move { later() }).is_err() {
        check();
    }
    let weak = Rc::downgrade(&core);
    drop(core);
    let id = grid
        .el
        .props
        .iter()
        .filter(|p| matches!(p, Prop::AccessibilityIdentifier(_)))
        .cloned()
        .collect::<Vec<_>>();
    let grid = std::cell::RefCell::new(Some(grid));
    View {
        place: None,
        node: ViewNode::Dyn(DynView {
            builder: Rc::new(move || {
                if take_over.get() {
                    if let Some(grid) = grid.borrow_mut().take() {
                        // The focus the live view had comes with the grid
                        // once the update has settled, if it is in the
                        // same window and nothing (a modal, a focus call)
                        // took the focus meanwhile.
                        if let Some(mark) = weak.upgrade().and_then(|c| c.take_hand_focus()) {
                            let weak = weak.clone();
                            let _ = crate::runtime::spawn_local(async move {
                                if let Some(core) = weak.upgrade() {
                                    core.focus.focus_after(&mark);
                                }
                            });
                        }
                        return crate::reactive::untrack(|| build(grid));
                    }
                }
                // No room, whatever the app's style: only the test id.
                let mut column = Column::new().hidden(true);
                let target = column.el_mut();
                target.props.extend(id.iter().cloned());
                target.push_static_prop(Prop::AccessibilityHidden(true));
                column.into()
            }),
            style: Box::new(Style::default()),
            transparent: true,
            inline: None,
            roots: Default::default(),
        }),
    }
}

/// The grid's view, built in the scope of the node it is mounted in.
fn build(grid: CellGrid) -> View {
    let CellGrid {
        mut el,
        handle,
        config,
        on_clear,
        native: _,
    } = grid;
    // The host it is mounted in decides, not the one it was built in.
    let native = super::chrome::supports(|c| c.cell_grid, "cell_grid", "a cell grid");
    let core = handle.0.clone();
    core.new_mount();
    let interactive = config.interactive();
    let selectable = config.options.selectable;
    let options = config.options.clone();
    core.configure(config);
    // The theme's colours, followed.
    let theme = crate::theme::use_theme();
    let platform = crate::runtime::with_current_host(|host, _, _| host.platform())
        .unwrap_or_else(crate::theme::Platform::current);
    let weak = Rc::downgrade(&core);
    effect(move || {
        let colors = theme
            .with(|t| t.terminal_colors(platform, theme.appearance(), theme.increase_contrast()));
        let core = weak.clone();
        untrack(move || {
            if let Some(core) = core.upgrade() {
                core.set_colors(colors);
            }
        });
    });
    // Reduced motion steadies the cursor.
    let environment = crate::runtime::with_current_host(|host, _, _| {
        super::presentation::environment_signal(host)
    })
    .flatten();
    if let Some(environment) = environment {
        let weak = Rc::downgrade(&core);
        effect(move || {
            let reduce = environment.with(|e| e.reduce_motion);
            let core = weak.clone();
            untrack(move || {
                if let Some(core) = core.upgrade() {
                    core.set_reduce_motion(reduce);
                }
            });
        });
    }
    if !native {
        return fallback(el, &core, &handle);
    }
    el.push_static_prop(Prop::CellInput(interactive));
    // The family the core measured with, for the backend to draw in
    // (the size is in `CellMetrics`).
    el.push_static_prop(Prop::FontFamily(options.font));
    el.push_static_prop(Prop::OptionAsMeta(options.option_key == OptionKey::Meta));
    el.push_static_prop(Prop::PointerEvents(PointerMask::ALL));
    match options.size {
        GridSize::Fit => {
            el.style.flex_grow = 1.0;
        }
        GridSize::Fixed { columns, rows } => {
            // Whole cells at the window's scale, which cells round to:
            // measured again when the pump finds another scale.
            let style = cell_style(&options);
            let measurer = crate::runtime::current_measurer();
            let measure = move |scale: f32| match &measurer {
                Some(measurer) => measurer.cell_metrics(&style, scale),
                None => crate::protocol::HeuristicMeasurer.cell_metrics(&style, scale),
            };
            let (auto_width, auto_height) =
                (el.style.width == Dim::Auto, el.style.height == Dim::Auto);
            let scale = signal(1.0f32);
            core.set_natural_scale(scale);
            let size = move |style: &mut Style| {
                let m = measure(scale.get());
                if auto_width {
                    style.width = Dim::Px(columns as f32 * m.width);
                }
                if auto_height {
                    style.height = Dim::Px(rows as f32 * m.height);
                }
            };
            size(&mut el.style);
            if auto_width || auto_height {
                el.interaction.restyle = Some(Rc::new(size));
            }
        }
    }
    let menu = match options.menu {
        GridMenu::Standard => {
            let weak = Rc::downgrade(&core);
            Some(Rc::new(move || {
                standard_menu(weak.clone(), interactive, selectable, on_clear.clone())
            }) as Rc<dyn Fn() -> Menu>)
        }
        GridMenu::Custom(menu) => Some(menu),
        GridMenu::None => None,
    };
    if let Some(menu) = menu {
        el.handlers.context_menu = Some(super::presentation::ContextMenuSource {
            build: super::presentation::menu_of_widget(move || menu()),
            owner: crate::reactive::current_scope(),
            mounted: None,
        });
        el.push_static_prop(Prop::ContextMenu(true));
    }
    View {
        place: None,
        node: ViewNode::Element(el),
    }
}

/// Without `cell_grid`: a read-only scroll view with one monospaced label
/// per line of the screen, in one colour.
///
/// The scroll view takes over what names the grid: its test id, label,
/// help, tooltip and whether it is hidden, so a test or an assistive
/// client finds it with the capability on or off.
fn fallback(mut el: Box<Element>, core: &Rc<GridCore>, handle: &CellGridHandle) -> View {
    // One label per row of the screen: as many as it has now, and as many
    // as it has after a writer resizes it. Filled now from the screen, so
    // the first frame shows it, unless a writer holds the lock; then by
    // the UI on each mount and change.
    let rows = handle.size().rows as usize;
    let lines = signal(
        core.screen_rows()
            .unwrap_or_else(|| vec![String::new(); rows]),
    );
    core.set_fallback(lines);
    let count = crate::reactive::memo(move || lines.with(|l| l.len()));
    let column = super::Dyn::new(move || {
        let mut column = Column::new();
        for row in 0..count.get() {
            column = column.child(
                Text::dynamic(move || lines.with(|l| l.get(row).cloned().unwrap_or_default()))
                    .font_family(FontFamily::Mono),
            );
        }
        column.into()
    });
    let mut scroll = Scroll::new(column);
    scroll.el_mut().style = el.style;
    if scroll.el_mut().style.flex_grow == 0.0 {
        scroll.el_mut().style.flex_grow = 1.0;
    }
    // Bound so writers wake the UI, which fills the labels.
    scroll.el_mut().interaction.focus_handle = el.interaction.focus_handle.take();
    scroll.el_mut().interaction.hidden = el.interaction.hidden.take();
    let names = [
        Prop::AccessibilityIdentifier(String::new()),
        Prop::AccessibilityLabel(String::new()),
        Prop::AccessibilityHelp(String::new()),
        Prop::AccessibilityHidden(false),
        Prop::Tooltip(String::new()),
    ]
    .map(|p| std::mem::discriminant(&p));
    let target = scroll.el_mut();
    target.props.extend(
        el.props
            .drain(..)
            .filter(|p| names.contains(&std::mem::discriminant(p))),
    );
    target
        .dyn_props
        .extend(el.dyn_props.drain(..).filter(|p| names.contains(&p.kind())));
    scroll.into()
}
