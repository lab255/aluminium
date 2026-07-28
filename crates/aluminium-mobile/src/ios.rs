//! The UIKit backend: real `UILabel`/`UIButton`/`UITextField`/`UISwitch`/
//! `UISlider`/`UIScrollView`/`UITextView`/`UIImageView`/`UIProgressView`/
//! pop-up-`UIButton` controls driven by the Aluminium protocol.
//!
//! # Structure
//!
//! * [`IosBackend`] implements [`Backend`]. `run` stores the [`UiCore`] in a
//!   thread-local, installs a UIKit text measurer, and enters
//!   `UIApplicationMain` (which never returns on iOS).
//! * `AluminiumAppDelegate` (the `UIApplicationDelegate`) picks the core back
//!   up in `application:didFinishLaunchingWithOptions:`, applies the initial
//!   mutation batch, and shows the window(s).
//! * Each `CreateWindow` becomes a full-screen `UIWindow` whose root
//!   `AluminiumRootViewController` hosts a single plain *content* `UIView`
//!   pinned to the safe area. All `NativeParent::Window` widgets are
//!   frame-positioned subviews of that content view. UIKit is y-down with a
//!   top-left origin natively, exactly like the protocol, so frames are
//!   applied verbatim (no flipping, no scale conversion — UIKit coordinates
//!   are already logical points).
//! * User interactions arrive through target-action on a single
//!   `AluminiumEventProxy` object; each control registers the proxy with a
//!   per-kind selector, the proxy maps the sender pointer back to a
//!   [`WidgetId`] and feeds an [`Event`] to the core, applying the returned
//!   batch synchronously on the main thread.
//!
//! # iOS-specific contract notes
//!
//! * **Window geometry** — iOS dictates window size; the requested
//!   width/height/min-size from `CreateWindow` are ignored and the window
//!   covers the screen. The core starts laying out at the requested size and
//!   receives the real safe-area size via `Event::WindowResized` on the first
//!   layout pass (`viewDidLayoutSubviews`), which also fires on rotation and
//!   split-view changes. Apps that use `use_breakpoint()` restructure
//!   automatically (`Breakpoint::Compact` is the phone size class).
//! * **`Mutation::Quit` is a no-op.** iOS applications must not terminate
//!   themselves: there is no supported API for exiting, and apps that call
//!   `exit()` are rejected by App Review. The user leaves via the Home
//!   gesture and the OS suspends/terminates the process. `Quit` therefore
//!   only marks the batch as final; the run loop keeps serving the (now
//!   windowless) app until the OS reclaims it.
//! * **`CloseWindow`** hides the `UIWindow` (`setHidden(true)`); the process
//!   keeps running, matching the point above.
//! * **Checkbox** — UIKit has no checkbox control. `WidgetKind::Checkbox` is
//!   composed as a container `UIControl` holding a `UISwitch` plus an
//!   adjacent `UILabel`. The shared layout engine sizes a checkbox as
//!   *text + 24×6 pt of chrome* (see `layout::chrome_insets` in the core), so
//!   the switch is scaled with an affine transform to fit the 24-pt leading
//!   chrome column (a mini-switch, ~20×12 pt). Tapping anywhere in the
//!   container toggles it (the container is a `UIControl` firing
//!   `TouchUpInside`), which keeps the effective hit target at the full
//!   control frame despite the small switch. The label text is mirrored into
//!   the switch's `accessibilityLabel` for VoiceOver.
//! * **ProgressBar indeterminate** — `UIProgressView` has no
//!   indeterminate/marquee mode. The bar carries a centered
//!   `UIActivityIndicatorView` subview: `Indeterminate(true)` empties the
//!   track and starts the spinner, `false` stops it and restores the most
//!   recent `Value` (mirrored protocol state lives next to the views, since
//!   `UIProgressView` only stores a normalized 0..=1 fraction).
//! * **Select** — the modern pop-up button: a `UIButton` with
//!   `showsMenuAsPrimaryAction` + `changesSelectionAsPrimaryAction` showing
//!   a `UIMenu` of `UIAction`s, the checked one providing the button title.
//!   `Items`/`Selected` changes rebuild the menu (the documented way to
//!   mutate a button menu programmatically); only a user pick runs an
//!   action's handler block, so programmatic changes and clamps never emit
//!   `SelectionChanged`.
//! * **Programmatic prop sets never echo events**: UIKit does not fire
//!   `UIControlEvents` for programmatic `setText:`/`setOn:animated:`/
//!   `setValue:`, so no suppression flag is needed for props. The same holds
//!   for `UITextView`'s delegate — `textViewDidChange:` is only sent for
//!   user-initiated edits, not programmatic `setText:`. A re-entrancy guard
//!   still protects `handle_event` against a hypothetical synchronous layout
//!   pass occurring while a batch is being applied.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::{
    AluError, App, Backend, Event, ImageFit, Mutation, NativeParent, Prop, Rect, Size, TextAlign,
    TextMeasurer, TextStyle, UiCore, WidgetId, WidgetKind, WindowId,
};
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::{CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSDictionary, NSObject, NSObjectProtocol, NSString};
use objc2_ui_kit::{
    NSFontAttributeName, NSLineBreakMode, NSObjectUIAccessibility, NSStringDrawingOptions,
    NSStringNSExtendedStringDrawing, NSTextAlignment, UIAction, UIActivityIndicatorView,
    UIApplication, UIApplicationDelegate, UIApplicationLaunchOptionsKey, UIButton, UIButtonType,
    UIColor, UIControl, UIControlEvents, UIControlState, UIFont, UIImage, UIImageView, UILabel,
    UIMenu, UIMenuElement, UIMenuElementState, UIProgressView, UIScreen, UIScrollView,
    UIScrollViewDelegate, UISlider, UISwitch, UITextBorderStyle, UITextField, UITextView,
    UITextViewDelegate, UIView, UIViewContentMode, UIViewController, UIWindow,
};

/// Width of the leading "checkbox chrome" column, mirroring the core's
/// `layout::chrome_insets` for `WidgetKind::Checkbox` (24×6 pt). The layout
/// engine sizes checkbox frames as text + these insets on every platform, so
/// the backend positions the switch inside the 24-pt column and the label
/// after it.
const CHECKBOX_CHROME_W: CGFloat = 24.0;

/// Scale applied to the composed checkbox's `UISwitch` so its native 51×31 pt
/// footprint fits the 24-pt chrome column (51 × 0.392 ≈ 20 pt wide).
const CHECKBOX_SWITCH_SCALE: CGFloat = 20.0 / 51.0;

thread_local! {
    /// Hands the [`UiCore`] from [`Backend::run`] to the application
    /// delegate, which UIKit instantiates for us inside `UIApplicationMain`.
    static PENDING_CORE: RefCell<Option<UiCore>> = const { RefCell::new(None) };
}

// ---------------------------------------------------------------------------
// Text measurement
// ---------------------------------------------------------------------------

/// [`TextMeasurer`] backed by `-[NSString boundingRectWithSize:options:
/// attributes:context:]` with the system font, so layout matches what
/// `UILabel`/`UIButton` render. Fonts are cached per (size, bold) to keep the
/// synchronous measurement path allocation-light.
struct UiKitMeasurer {
    fonts: RefCell<HashMap<(u32, bool), Retained<UIFont>>>,
}

impl UiKitMeasurer {
    fn new() -> Self {
        Self {
            fonts: RefCell::new(HashMap::new()),
        }
    }

    fn font(&self, style: &TextStyle) -> Retained<UIFont> {
        let key = (style.size.to_bits(), style.bold);
        if let Some(font) = self.fonts.borrow().get(&key) {
            return font.clone();
        }
        let font = if style.bold {
            UIFont::boldSystemFontOfSize(style.size as CGFloat)
        } else {
            UIFont::systemFontOfSize(style.size as CGFloat)
        };
        self.fonts.borrow_mut().insert(key, font.clone());
        font
    }
}

impl TextMeasurer for UiKitMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let font = self.font(style);
        // SAFETY: `font` is a valid UIFont; `lineHeight` has no preconditions.
        let line_height = unsafe { font.lineHeight() };
        if text.is_empty() {
            return Size::new(0.0, line_height.ceil() as f32);
        }
        let ns = NSString::from_str(text);
        // SAFETY: NSFontAttributeName is a valid constant exported by UIKit.
        let key: &NSString = unsafe { NSFontAttributeName };
        let font_obj: &AnyObject = &font;
        let attrs: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[key], &[font_obj]);
        let bound = CGSize::new(
            max_width.map(|w| w as CGFloat).unwrap_or(CGFloat::MAX),
            CGFloat::MAX,
        );
        // SAFETY: the attributes dictionary maps NSAttributedStringKey to a
        // UIFont, which is what the API requires for NSFontAttributeName.
        let rect = unsafe {
            ns.boundingRectWithSize_options_attributes_context(
                bound,
                NSStringDrawingOptions::UsesLineFragmentOrigin,
                Some(&attrs),
                None,
            )
        };
        let mut width = rect.size.width.ceil();
        if let Some(max) = max_width {
            width = width.min(max as CGFloat);
        }
        Size::new(width as f32, rect.size.height.ceil() as f32)
    }
}

// ---------------------------------------------------------------------------
// Native widget bookkeeping
// ---------------------------------------------------------------------------

/// The retained UIKit control(s) behind one [`WidgetId`].
enum NativeWidget {
    Label(Retained<UILabel>),
    Button(Retained<UIButton>),
    TextInput(Retained<UITextField>),
    /// Composed checkbox: `container` receives the layout frame and taps,
    /// `switch_` shows the on/off state (scaled to the chrome column), and
    /// `label` shows the text next to it.
    Checkbox {
        container: Retained<UIControl>,
        switch_: Retained<UISwitch>,
        label: Retained<UILabel>,
    },
    Slider(Retained<UISlider>),
    Scroll(Retained<UIScrollView>),
    TextArea(Retained<UITextView>),
    Image(Retained<UIImageView>),
    /// Composed progress bar: the `bar` track shows determinate progress;
    /// the overlaid `spinner` supplies the indeterminate animation
    /// `UIProgressView` itself lacks (it has no marquee mode).
    ProgressBar {
        bar: Retained<UIProgressView>,
        spinner: Retained<UIActivityIndicatorView>,
        /// Mirrored protocol state: `UIProgressView` only stores a
        /// normalized 0..=1 fraction, so `Range`/`Value`/`Indeterminate`
        /// are kept here to re-normalize on range changes and to restore
        /// the most recent value when `Indeterminate` flips back off.
        min: Cell<f64>,
        max: Cell<f64>,
        value: Cell<f64>,
        indeterminate: Cell<bool>,
    },
    /// Pop-up button: the menu's checked `UIAction` is the selection and
    /// provides the button title (`changesSelectionAsPrimaryAction`).
    Select {
        button: Retained<UIButton>,
        /// Mirror of the option list; menu contents/selection can only be
        /// changed programmatically by rebuilding the `UIMenu`, which needs
        /// the full list on every `Items`/`Selected` application.
        items: RefCell<Vec<String>>,
        /// Current selection index (0 for an empty list).
        selected: Cell<usize>,
    },
}

impl NativeWidget {
    /// The view that receives `SetFrame` and is attached to the parent.
    fn view(&self) -> &UIView {
        match self {
            NativeWidget::Label(v) => v,
            NativeWidget::Button(v) => v,
            NativeWidget::TextInput(v) => v,
            NativeWidget::Checkbox { container, .. } => container,
            NativeWidget::Slider(v) => v,
            NativeWidget::Scroll(v) => v,
            NativeWidget::TextArea(v) => v,
            NativeWidget::Image(v) => v,
            NativeWidget::ProgressBar { bar, .. } => bar,
            NativeWidget::Select { button, .. } => button,
        }
    }
}

/// One native widget plus the font state needed to recompose `UIFont`s when
/// `FontSize`/`Bold` arrive independently.
struct WidgetEntry {
    native: NativeWidget,
    font_size: f32,
    bold: bool,
}

/// One `CreateWindow` result: the window, its root controller, and the
/// safe-area-pinned content view that hosts `NativeParent::Window` widgets.
struct WindowEntry {
    window: Retained<UIWindow>,
    controller: Retained<RootViewController>,
    content: Retained<UIView>,
}

/// All backend state, shared (via `Rc`) between the app delegate, the view
/// controllers, and the event proxy. Main-thread only, like the core.
struct Shared {
    core: UiCore,
    mtm: MainThreadMarker,
    widgets: RefCell<HashMap<u64, WidgetEntry>>,
    windows: RefCell<HashMap<u32, WindowEntry>>,
    /// Reverse map from a control's object address to its widget id, for
    /// target-action sender lookup. Contains only event-emitting views.
    by_ptr: RefCell<HashMap<usize, WidgetId>>,
    /// The single target-action receiver all controls point at.
    proxy: RefCell<Option<Retained<EventProxy>>>,
    /// Re-entrancy guard: `handle_event` must never be called while a batch
    /// is being applied. UIKit schedules layout on the run loop rather than
    /// running it inside our setters, so this should never trip; it is
    /// defense in depth (a skipped resize is re-delivered by the next layout
    /// pass).
    dispatching: Cell<bool>,
}

fn ptr_key(view: &UIView) -> usize {
    view as *const UIView as usize
}

fn cg_rect(r: Rect) -> CGRect {
    CGRect::new(
        CGPoint::new(r.x as CGFloat, r.y as CGFloat),
        CGSize::new(r.width as CGFloat, r.height as CGFloat),
    )
}

/// Normalize a `ProgressBar` value into `UIProgressView`'s 0..=1 fraction,
/// clamped. A degenerate range (`max <= min`) maps to 0.
fn progress_fraction(min: f64, max: f64, value: f64) -> std::os::raw::c_float {
    if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0) as std::os::raw::c_float
    } else {
        0.0
    }
}

impl Shared {
    fn new(core: UiCore, mtm: MainThreadMarker) -> Rc<Self> {
        let shared = Rc::new(Shared {
            core,
            mtm,
            widgets: RefCell::new(HashMap::new()),
            windows: RefCell::new(HashMap::new()),
            by_ptr: RefCell::new(HashMap::new()),
            proxy: RefCell::new(None),
            dispatching: Cell::new(false),
        });
        let proxy = EventProxy::new(mtm, Rc::downgrade(&shared));
        *shared.proxy.borrow_mut() = Some(proxy);
        shared
    }

    fn proxy(&self) -> Retained<EventProxy> {
        self.proxy
            .borrow()
            .clone()
            .expect("event proxy is created in Shared::new")
    }

    /// Feed one event to the core and apply the resulting batch. Guards
    /// against re-entrant delivery (see [`Shared::dispatching`]).
    fn dispatch(self: &Rc<Self>, event: Event) {
        if self.dispatching.replace(true) {
            return;
        }
        let batch = self.core.handle_event(event);
        self.apply(batch);
        self.dispatching.set(false);
    }

    /// Apply one mutation batch, strictly in order.
    fn apply(self: &Rc<Self>, batch: Vec<Mutation>) {
        for mutation in batch {
            match mutation {
                Mutation::CreateWindow { window, title, .. } => {
                    // iOS dictates window geometry: requested/min sizes are
                    // ignored, the window covers the screen, and the real
                    // safe-area size reaches the core via WindowResized on
                    // the first layout pass.
                    self.create_window(window, &title);
                }
                Mutation::SetWindowTitle { window, title } => {
                    let windows = self.windows.borrow();
                    if let Some(entry) = windows.get(&window.0) {
                        // No title bar on iOS; keep the controller title so
                        // the name shows up if the app is ever embedded in a
                        // navigation controller, and in accessibility tools.
                        entry.controller.setTitle(Some(&NSString::from_str(&title)));
                    } else {
                        debug_assert!(false, "SetWindowTitle for unknown {window:?}");
                    }
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                } => {
                    self.create_widget(id, kind, parent);
                    for prop in props {
                        self.apply_prop(id, prop);
                    }
                }
                Mutation::SetProp { id, prop } => self.apply_prop(id, prop),
                Mutation::SetFrame { id, frame } => self.set_frame(id, frame),
                Mutation::SetScrollContentSize { id, width, height } => {
                    let widgets = self.widgets.borrow();
                    match widgets.get(&id.0).map(|e| &e.native) {
                        Some(NativeWidget::Scroll(scroll)) => {
                            scroll.setContentSize(CGSize::new(width as CGFloat, height as CGFloat));
                        }
                        _ => debug_assert!(false, "SetScrollContentSize for non-scroll {id}"),
                    }
                }
                Mutation::Destroy { id } => self.destroy_widget(id),
                Mutation::CloseWindow { window } => {
                    let windows = self.windows.borrow();
                    if let Some(entry) = windows.get(&window.0) {
                        entry.window.setHidden(true);
                    } else {
                        debug_assert!(false, "CloseWindow for unknown {window:?}");
                    }
                }
                Mutation::Quit => {
                    // Deliberate no-op. iOS apps must not self-terminate
                    // (there is no supported exit API and App Review rejects
                    // programmatic exits); the OS owns process lifetime. The
                    // core has already torn the UI down at this point.
                }
            }
        }
    }

    fn create_window(self: &Rc<Self>, id: WindowId, title: &str) {
        let mtm = self.mtm;
        // A classic (non-scene) UIWindow covering the screen. Requires the
        // app's Info.plist to not declare a UIApplicationSceneManifest,
        // which is the default for cargo-mobile2 / plain xcodegen projects.
        // mainScreen/initWithFrame are deprecated in favor of UIScene
        // equivalents, but they are the correct APIs for the classic
        // app-delegate lifecycle this backend uses.
        #[allow(deprecated)]
        let screen_bounds = UIScreen::mainScreen(mtm).bounds();
        #[allow(deprecated)]
        let window = UIWindow::initWithFrame(UIWindow::alloc(mtm), screen_bounds);
        let controller = RootViewController::new(
            mtm,
            RootControllerIvars {
                state: Rc::downgrade(self),
                window: id.0,
            },
        );
        controller.setTitle(Some(&NSString::from_str(title)));
        window.setRootViewController(Some(&controller));

        // The controller's view fills the window; the content view is pinned
        // to the safe area by viewDidLayoutSubviews and hosts all
        // window-parented widgets so frames never underlap the notch or the
        // home indicator.
        let root_view = controller
            .view()
            .expect("UIViewController creates its view on demand");
        root_view.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
        let content = UIView::new(mtm);
        content.setFrame(root_view.bounds());
        root_view.addSubview(&content);

        self.windows.borrow_mut().insert(
            id.0,
            WindowEntry {
                window,
                controller,
                content,
            },
        );
    }

    fn create_widget(&self, id: WidgetId, kind: WidgetKind, parent: NativeParent) {
        let mtm = self.mtm;
        let proxy = self.proxy();
        let target: &AnyObject = &proxy;
        let native = match kind {
            WidgetKind::Label => {
                let label = UILabel::new(mtm);
                NativeWidget::Label(label)
            }
            WidgetKind::Button => {
                let button = UIButton::buttonWithType(UIButtonType::System, mtm);
                // SAFETY: `proxy` implements `buttonTapped:` (see
                // EventProxy) and is retained by `Shared` for the app's
                // lifetime; UIControl targets are unretained.
                unsafe {
                    button.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(buttonTapped:),
                        UIControlEvents::TouchUpInside,
                    );
                }
                self.by_ptr.borrow_mut().insert(ptr_key(&button), id);
                NativeWidget::Button(button)
            }
            WidgetKind::TextInput => {
                let field = UITextField::new(mtm);
                field.setBorderStyle(UITextBorderStyle::RoundedRect);
                // SAFETY: as above; the proxy implements both selectors.
                unsafe {
                    field.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(textEdited:),
                        UIControlEvents::EditingChanged,
                    );
                    field.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(textSubmitted:),
                        UIControlEvents::EditingDidEndOnExit,
                    );
                }
                self.by_ptr.borrow_mut().insert(ptr_key(&field), id);
                NativeWidget::TextInput(field)
            }
            WidgetKind::Checkbox => {
                let container = UIControl::new(mtm);
                let switch_ = UISwitch::initWithFrame(UISwitch::alloc(mtm), CGRect::ZERO);
                // Scale the 51×31 pt switch down into the 24 pt chrome
                // column the shared layout allocates for a checkbox glyph.
                switch_.setTransform(CGAffineTransform {
                    a: CHECKBOX_SWITCH_SCALE,
                    b: 0.0,
                    c: 0.0,
                    d: CHECKBOX_SWITCH_SCALE,
                    tx: 0.0,
                    ty: 0.0,
                });
                let label = UILabel::new(mtm);
                container.addSubview(&switch_);
                container.addSubview(&label);
                // SAFETY: as above; the proxy implements both selectors.
                unsafe {
                    switch_.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(switchToggled:),
                        UIControlEvents::ValueChanged,
                    );
                    // Tapping the label/blank area toggles too, keeping the
                    // hit target at the full control frame.
                    container.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(checkboxTapped:),
                        UIControlEvents::TouchUpInside,
                    );
                }
                let mut by_ptr = self.by_ptr.borrow_mut();
                by_ptr.insert(ptr_key(&switch_), id);
                by_ptr.insert(ptr_key(&container), id);
                NativeWidget::Checkbox {
                    container,
                    switch_,
                    label,
                }
            }
            WidgetKind::Slider => {
                let slider = UISlider::initWithFrame(UISlider::alloc(mtm), CGRect::ZERO);
                // UISlider fires ValueChanged continuously during a drag by
                // default (`isContinuous == true`), as the contract wants.
                // SAFETY: as above; the proxy implements the selector.
                unsafe {
                    slider.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(sliderChanged:),
                        UIControlEvents::ValueChanged,
                    );
                }
                self.by_ptr.borrow_mut().insert(ptr_key(&slider), id);
                NativeWidget::Slider(slider)
            }
            WidgetKind::Scroll => {
                let scroll = UIScrollView::initWithFrame(UIScrollView::alloc(mtm), CGRect::ZERO);
                NativeWidget::Scroll(scroll)
            }
            WidgetKind::TextArea => {
                let view = UITextView::new(mtm);
                // Edits arrive through the delegate rather than
                // target-action: UITextView is not a UIControl. The proxy
                // conforms to UITextViewDelegate; textViewDidChange: →
                // TextChanged (user edits only — programmatic setText: does
                // not call the delegate).
                // SAFETY: the delegate is stored as a weak reference; the
                // proxy is retained by `Shared` for the app's lifetime.
                unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*proxy))) };
                self.by_ptr.borrow_mut().insert(ptr_key(&view), id);
                NativeWidget::TextArea(view)
            }
            WidgetKind::Image => {
                let image_view = UIImageView::new(mtm);
                // Contain is the protocol's default fit.
                image_view.setContentMode(UIViewContentMode::ScaleAspectFit);
                // Cover must crop to the frame; clipping is harmless for the
                // other fits (Contain letterboxes inside the frame, Stretch
                // fills it exactly), so it is simply always on.
                image_view.setClipsToBounds(true);
                NativeWidget::Image(image_view)
            }
            WidgetKind::ProgressBar => {
                let bar = UIProgressView::new(mtm);
                let spinner = UIActivityIndicatorView::new(mtm);
                // hidesWhenStopped defaults to true: the spinner is
                // invisible until Indeterminate(true) starts it. It lives on
                // the (unclipped) bar so one view owns the widget frame;
                // set_frame keeps it centered on the track.
                bar.addSubview(&spinner);
                NativeWidget::ProgressBar {
                    bar,
                    spinner,
                    // The protocol default range; a Create always carries an
                    // explicit Range prop, this is just a safe fallback.
                    min: Cell::new(0.0),
                    max: Cell::new(1.0),
                    value: Cell::new(0.0),
                    indeterminate: Cell::new(false),
                }
            }
            WidgetKind::Select => {
                let button = UIButton::buttonWithType(UIButtonType::System, mtm);
                // The modern pop-up-button idiom: tapping the button opens
                // its menu, and the checked action's title is displayed as
                // the button title. Events come from the UIAction handler
                // blocks installed by rebuild_select_menu, not target-action.
                button.setShowsMenuAsPrimaryAction(true);
                button.setChangesSelectionAsPrimaryAction(true);
                NativeWidget::Select {
                    button,
                    items: RefCell::new(Vec::new()),
                    selected: Cell::new(0),
                }
            }
        };

        // Attach to the native parent. Subviews of a UIScrollView live in
        // its content coordinate space (frames unaffected by scrolling),
        // which is exactly the protocol's ScrollContent space.
        {
            let windows = self.windows.borrow();
            let widgets = self.widgets.borrow();
            let parent_view: &UIView = match parent {
                NativeParent::Window(w) => match windows.get(&w.0) {
                    Some(entry) => &entry.content,
                    None => {
                        debug_assert!(false, "widget {id} created in unknown window {w:?}");
                        return;
                    }
                },
                NativeParent::ScrollContent(s) => match widgets.get(&s.0).map(|e| &e.native) {
                    Some(NativeWidget::Scroll(scroll)) => scroll,
                    _ => {
                        debug_assert!(false, "widget {id} created in unknown scroll {s}");
                        return;
                    }
                },
            };
            parent_view.addSubview(native.view());
        }

        let default_style = TextStyle::default();
        let mut widgets = self.widgets.borrow_mut();
        widgets.insert(
            id.0,
            WidgetEntry {
                native,
                font_size: default_style.size,
                bold: default_style.bold,
            },
        );
        // UIKit's default control font (17 pt) differs from the core's
        // default text style, which the measurer used for layout. Set the
        // font explicitly so rendering matches measurement; Create props may
        // immediately override it via FontSize/Bold.
        if let Some(entry) = widgets.get(&id.0) {
            Self::update_font(entry);
        }
    }

    fn destroy_widget(&self, id: WidgetId) {
        let Some(entry) = self.widgets.borrow_mut().remove(&id.0) else {
            debug_assert!(false, "Destroy for unknown widget {id}");
            return;
        };
        let mut by_ptr = self.by_ptr.borrow_mut();
        by_ptr.remove(&ptr_key(entry.native.view()));
        if let NativeWidget::Checkbox { switch_, .. } = &entry.native {
            by_ptr.remove(&ptr_key(switch_));
        }
        // The core destroys leaf-first, so a Scroll's children are already
        // gone; removing the view drops any remaining native subviews.
        entry.native.view().removeFromSuperview();
    }

    fn set_frame(&self, id: WidgetId, frame: Rect) {
        let widgets = self.widgets.borrow();
        let Some(entry) = widgets.get(&id.0) else {
            debug_assert!(false, "SetFrame for unknown widget {id}");
            return;
        };
        entry.native.view().setFrame(cg_rect(frame));
        if let NativeWidget::Checkbox { switch_, label, .. } = &entry.native {
            // Internal checkbox layout: mini-switch centered in the leading
            // chrome column, label filling the rest. `center` is expressed in
            // the container's coordinates and is transform-safe.
            let height = frame.height as CGFloat;
            switch_.setCenter(CGPoint::new(CHECKBOX_CHROME_W / 2.0, height / 2.0));
            label.setFrame(CGRect::new(
                CGPoint::new(CHECKBOX_CHROME_W, 0.0),
                CGSize::new(
                    (frame.width as CGFloat - CHECKBOX_CHROME_W).max(0.0),
                    height,
                ),
            ));
        }
        if let NativeWidget::ProgressBar { spinner, .. } = &entry.native {
            // Keep the indeterminate spinner centered on the track. The
            // spinner keeps its intrinsic size (~20 pt) and may extend past
            // the bar's thin frame — the bar does not clip subviews.
            spinner.setCenter(CGPoint::new(
                frame.width as CGFloat / 2.0,
                frame.height as CGFloat / 2.0,
            ));
        }
    }

    /// Apply one prop to one widget, ignoring props that don't apply to the
    /// widget's kind (per the backend contract).
    fn apply_prop(self: &Rc<Self>, id: WidgetId, prop: Prop) {
        let mut widgets = self.widgets.borrow_mut();
        let Some(entry) = widgets.get_mut(&id.0) else {
            debug_assert!(false, "SetProp for unknown widget {id}");
            return;
        };

        // Font-affecting props recompose the UIFont from stored state.
        match prop {
            Prop::FontSize(size) => {
                entry.font_size = size;
                Self::update_font(entry);
                return;
            }
            Prop::Bold(bold) => {
                entry.bold = bold;
                Self::update_font(entry);
                return;
            }
            _ => {}
        }

        match &entry.native {
            NativeWidget::Label(label) => match prop {
                Prop::Text(text) => label.setText(Some(&NSString::from_str(&text))),
                Prop::TextColor(color) => {
                    let ui_color = match color {
                        Some(c) => UIColor::colorWithRed_green_blue_alpha(
                            c.r as CGFloat / 255.0,
                            c.g as CGFloat / 255.0,
                            c.b as CGFloat / 255.0,
                            c.a as CGFloat / 255.0,
                        ),
                        // None restores the platform default; labelColor is
                        // dynamic and tracks light/dark mode.
                        None => UIColor::labelColor(),
                    };
                    // SAFETY: a concrete UIColor is always passed (never a
                    // dangling reference); Some(non-nil) is valid.
                    unsafe { label.setTextColor(Some(&ui_color)) };
                }
                Prop::Wrap(wrap) => {
                    if wrap {
                        label.setNumberOfLines(0);
                        label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
                    } else {
                        label.setNumberOfLines(1);
                        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                    }
                }
                Prop::Align(align) => label.setTextAlignment(match align {
                    // Natural resolves Start to the leading edge in RTL
                    // locales, which is what Start means on iOS.
                    TextAlign::Start => NSTextAlignment::Natural,
                    TextAlign::Center => NSTextAlignment::Center,
                    TextAlign::End => NSTextAlignment::Right,
                }),
                _ => {}
            },
            NativeWidget::Button(button) => match prop {
                Prop::Text(text) => button
                    .setTitle_forState(Some(&NSString::from_str(&text)), UIControlState::Normal),
                Prop::Enabled(enabled) => button.setEnabled(enabled),
                _ => {}
            },
            NativeWidget::TextInput(field) => match prop {
                Prop::Text(text) => {
                    // Controlled-input rule: don't touch the field (and its
                    // caret/selection) when the value is already current.
                    let current = field.text().map(|s| s.to_string()).unwrap_or_default();
                    if current != text {
                        field.setText(Some(&NSString::from_str(&text)));
                    }
                }
                Prop::Placeholder(text) => {
                    field.setPlaceholder(Some(&NSString::from_str(&text)));
                }
                Prop::Enabled(enabled) => field.setEnabled(enabled),
                _ => {}
            },
            NativeWidget::Checkbox {
                container,
                switch_,
                label,
            } => match prop {
                Prop::Text(text) => {
                    let ns = NSString::from_str(&text);
                    label.setText(Some(&ns));
                    // VoiceOver reads the visible label when focusing the
                    // switch.
                    switch_.setAccessibilityLabel(Some(&ns), self.mtm);
                }
                // Programmatic setOn does not fire ValueChanged, so no
                // Toggled echo (contract requirement).
                Prop::Checked(checked) => switch_.setOn_animated(checked, false),
                Prop::Enabled(enabled) => {
                    switch_.setEnabled(enabled);
                    container.setEnabled(enabled);
                    label.setEnabled(enabled); // dims the text
                }
                _ => {}
            },
            NativeWidget::Slider(slider) => match prop {
                // Programmatic setValue does not fire ValueChanged
                // (contract requirement).
                Prop::Value(value) => slider.setValue(value as std::os::raw::c_float),
                Prop::Range { min, max } => {
                    slider.setMinimumValue(min as std::os::raw::c_float);
                    slider.setMaximumValue(max as std::os::raw::c_float);
                }
                Prop::Enabled(enabled) => slider.setEnabled(enabled),
                _ => {}
            },
            NativeWidget::Scroll(_) => {}
            NativeWidget::TextArea(view) => match prop {
                Prop::Text(text) => {
                    // Controlled-input rule: don't touch the view (and its
                    // caret/selection) when the value is already current.
                    let current = view.text().to_string();
                    if current != text {
                        view.setText(Some(&NSString::from_str(&text)));
                    }
                }
                Prop::Enabled(enabled) => view.setEditable(enabled),
                _ => {}
            },
            NativeWidget::Image(image_view) => match prop {
                Prop::Source(path) => {
                    // Absolute, or relative to the process cwd — Foundation
                    // resolves partial paths against the current directory.
                    match UIImage::imageWithContentsOfFile(&NSString::from_str(&path)) {
                        Some(image) => image_view.setImage(Some(&image)),
                        None => {
                            // Contract: a failed load renders empty, never
                            // panics.
                            eprintln!("aluminium-mobile: failed to load image {path:?}");
                            image_view.setImage(None);
                        }
                    }
                }
                Prop::Fit(fit) => image_view.setContentMode(match fit {
                    ImageFit::Contain => UIViewContentMode::ScaleAspectFit,
                    ImageFit::Cover => UIViewContentMode::ScaleAspectFill,
                    ImageFit::Stretch => UIViewContentMode::ScaleToFill,
                }),
                _ => {}
            },
            NativeWidget::ProgressBar {
                bar,
                spinner,
                min,
                max,
                value,
                indeterminate,
            } => match prop {
                Prop::Value(v) => {
                    value.set(v);
                    // Ignored (not rendered) while indeterminate; the most
                    // recent value is restored when Indeterminate ends.
                    if !indeterminate.get() {
                        bar.setProgress(progress_fraction(min.get(), max.get(), v));
                    }
                }
                Prop::Range { min: lo, max: hi } => {
                    min.set(lo);
                    max.set(hi);
                    if !indeterminate.get() {
                        bar.setProgress(progress_fraction(lo, hi, value.get()));
                    }
                }
                Prop::Indeterminate(on) => {
                    indeterminate.set(on);
                    if on {
                        // UIProgressView has no marquee mode; empty the
                        // track and let the overlaid spinner carry the
                        // animation (see the module notes).
                        bar.setProgress(0.0);
                        spinner.startAnimating();
                    } else {
                        spinner.stopAnimating();
                        bar.setProgress(progress_fraction(min.get(), max.get(), value.get()));
                    }
                }
                _ => {}
            },
            NativeWidget::Select {
                button,
                items,
                selected,
            } => match prop {
                Prop::Items(new_items) => {
                    // Keep the selection when its index survives the new
                    // list, otherwise clamp to the last item (first if
                    // empty) — silently: rebuilding the menu never emits
                    // SelectionChanged.
                    let sel = selected.get().min(new_items.len().saturating_sub(1));
                    selected.set(sel);
                    *items.borrow_mut() = new_items;
                    self.rebuild_select_menu(id, button, &items.borrow(), sel);
                }
                Prop::Selected(index) => {
                    // Clamped to the item count — silently, like Items.
                    let sel = index.min(items.borrow().len().saturating_sub(1));
                    // Skipping the no-op rebuild also keeps the menu stable
                    // when the core echoes a user pick straight back.
                    if sel != selected.get() {
                        selected.set(sel);
                        self.rebuild_select_menu(id, button, &items.borrow(), sel);
                    }
                }
                Prop::Enabled(enabled) => button.setEnabled(enabled),
                _ => {}
            },
        }
    }

    /// (Re)build a `Select`'s pop-up menu from its mirrored items, checking
    /// the action at `selected` (which `changesSelectionAsPrimaryAction`
    /// shows as the button title). Rebuilding is the documented way to
    /// change a `UIButton` menu's contents or selection programmatically,
    /// and it never emits `SelectionChanged`: the only emitting path is a
    /// user pick running an action's handler block.
    fn rebuild_select_menu(
        self: &Rc<Self>,
        id: WidgetId,
        button: &UIButton,
        items: &[String],
        selected: usize,
    ) {
        let mtm = self.mtm;
        let mut actions: Vec<Retained<UIMenuElement>> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let state = Rc::downgrade(self);
            // Runs only when the user picks this option in the menu.
            let handler = RcBlock::new(move |_action: NonNull<UIAction>| {
                let Some(state) = state.upgrade() else {
                    return;
                };
                // Mirror the pick before reporting it, so a Selected echo
                // from the core compares equal and skips a menu rebuild.
                let known = {
                    let widgets = state.widgets.borrow();
                    match widgets.get(&id.0).map(|e| &e.native) {
                        Some(NativeWidget::Select { selected, .. }) => {
                            selected.set(index);
                            true
                        }
                        // A stale action outliving its widget (menus are
                        // torn down with the button, so this should not
                        // happen): swallow rather than report a dead id.
                        _ => false,
                    }
                };
                if known {
                    state.dispatch(Event::SelectionChanged { id, index });
                }
            });
            // SAFETY: RcBlock::as_ptr yields a valid block pointer, and
            // UIKit copies the block on the way in, so it outlives this
            // stack frame.
            let action = unsafe {
                UIAction::actionWithTitle_image_identifier_handler(
                    &NSString::from_str(item),
                    None,
                    None,
                    RcBlock::as_ptr(&handler),
                    mtm,
                )
            };
            if index == selected {
                action.setState(UIMenuElementState::On);
            }
            actions.push(Retained::into_super(action));
        }
        button.setMenu(Some(&UIMenu::menuWithChildren(
            &NSArray::from_retained_slice(&actions),
            mtm,
        )));
        if items.is_empty() {
            // An empty Select renders as an empty button; clear any stale
            // title left over from a previous non-empty list.
            button.setTitle_forState(Some(&NSString::from_str("")), UIControlState::Normal);
        }
    }

    /// Push the stored (size, bold) font state to whichever subview renders
    /// text for this widget.
    fn update_font(entry: &WidgetEntry) {
        let style = TextStyle {
            size: entry.font_size,
            bold: entry.bold,
        };
        let font = if style.bold {
            UIFont::boldSystemFontOfSize(style.size as CGFloat)
        } else {
            UIFont::systemFontOfSize(style.size as CGFloat)
        };
        match &entry.native {
            // SAFETY (all arms): passing Some(valid UIFont); nil is never
            // passed, which is the only documented hazard for setFont.
            NativeWidget::Label(label) => unsafe { label.setFont(Some(&font)) },
            NativeWidget::Button(button) => {
                if let Some(title_label) = button.titleLabel() {
                    unsafe { title_label.setFont(Some(&font)) };
                }
            }
            NativeWidget::TextInput(field) => field.setFont(Some(&font)),
            NativeWidget::Checkbox { label, .. } => unsafe { label.setFont(Some(&font)) },
            NativeWidget::TextArea(view) => view.setFont(Some(&font)),
            // No text (or, for Select, none the core measures — its frame is
            // a fixed default size and the pop-up title uses the system
            // font), so nothing to keep in sync with the measurer.
            NativeWidget::Slider(_)
            | NativeWidget::Scroll(_)
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar { .. }
            | NativeWidget::Select { .. } => {}
        }
    }

    /// Map a target-action sender back to its widget id.
    fn widget_for(&self, sender: &UIView) -> Option<WidgetId> {
        self.by_ptr.borrow().get(&ptr_key(sender)).copied()
    }

    /// Show every created window; called once after the initial batch so the
    /// first paint is fully laid out. The first window becomes key.
    fn show_windows(&self) {
        let windows = self.windows.borrow();
        let mut ids: Vec<u32> = windows.keys().copied().collect();
        ids.sort_unstable();
        for (i, wid) in ids.iter().enumerate() {
            let entry = &windows[wid];
            if i == 0 {
                entry.window.makeKeyAndVisible();
            } else {
                // iOS has no real multi-window story without scenes; extra
                // windows simply stack above the first, full-screen.
                entry.window.setHidden(false);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Objective-C classes
// ---------------------------------------------------------------------------

/// Ivars of [`EventProxy`].
struct ProxyIvars {
    state: Weak<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; EventProxy does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumEventProxy"]
    #[ivars = ProxyIvars]
    struct EventProxy;

    impl EventProxy {
        #[unsafe(method(buttonTapped:))]
        fn button_tapped(&self, sender: &UIButton) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    state.dispatch(Event::Clicked { id });
                }
            }
        }

        #[unsafe(method(textEdited:))]
        fn text_edited(&self, sender: &UITextField) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    let text = sender.text().map(|s| s.to_string()).unwrap_or_default();
                    state.dispatch(Event::TextChanged { id, text });
                }
            }
        }

        #[unsafe(method(textSubmitted:))]
        fn text_submitted(&self, sender: &UITextField) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    state.dispatch(Event::Submitted { id });
                }
            }
        }

        #[unsafe(method(switchToggled:))]
        fn switch_toggled(&self, sender: &UISwitch) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    let value = sender.isOn();
                    state.dispatch(Event::Toggled { id, value });
                }
            }
        }

        // Tap on the checkbox container (label / blank area): flip the
        // switch ourselves, then report the new value.
        #[unsafe(method(checkboxTapped:))]
        fn checkbox_tapped(&self, sender: &UIControl) {
            let Some(state) = self.ivars().state.upgrade() else {
                return;
            };
            let Some(id) = state.widget_for(sender) else {
                return;
            };
            let value = {
                let widgets = state.widgets.borrow();
                match widgets.get(&id.0).map(|e| &e.native) {
                    Some(NativeWidget::Checkbox { switch_, .. }) => {
                        let value = !switch_.isOn();
                        switch_.setOn_animated(value, true);
                        Some(value)
                    }
                    _ => None,
                }
            };
            if let Some(value) = value {
                state.dispatch(Event::Toggled { id, value });
            }
        }

        #[unsafe(method(sliderChanged:))]
        fn slider_changed(&self, sender: &UISlider) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    let value = sender.value() as f64;
                    state.dispatch(Event::ValueChanged { id, value });
                }
            }
        }
    }

    unsafe impl NSObjectProtocol for EventProxy {}

    // UITextViewDelegate's supertrait; every method is optional and none are
    // needed — conformance alone lets the proxy be a text view's delegate.
    unsafe impl UIScrollViewDelegate for EventProxy {}

    // TextArea edits arrive here rather than via target-action (UITextView
    // is not a UIControl). UIKit only sends textViewDidChange: for
    // user-initiated edits, never for programmatic setText:, so this needs
    // no suppression flag either.
    unsafe impl UITextViewDelegate for EventProxy {
        #[unsafe(method(textViewDidChange:))]
        fn text_view_did_change(&self, sender: &UITextView) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    let text = sender.text().to_string();
                    state.dispatch(Event::TextChanged { id, text });
                }
            }
        }
    }
);

impl EventProxy {
    fn new(mtm: MainThreadMarker, state: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ProxyIvars { state });
        // SAFETY: calling NSObject's designated initializer on a freshly
        // allocated instance.
        unsafe { msg_send![super(this), init] }
    }
}

/// Ivars of [`RootViewController`].
struct RootControllerIvars {
    state: Weak<Shared>,
    /// The protocol window this controller belongs to.
    window: u32,
}

define_class!(
    // SAFETY: UIViewController has no special subclassing requirements for
    // overriding layout callbacks; RootViewController does not implement
    // Drop.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumRootViewController"]
    #[ivars = RootControllerIvars]
    struct RootViewController;

    impl RootViewController {
        // Fires on the first layout pass after the window is shown, on
        // rotation, and on iPad split-view/slide-over changes — every case
        // where the content geometry changes.
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: calling the inherited implementation, as UIKit expects
            // from overrides.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            let Some(state) = self.ivars().state.upgrade() else {
                return;
            };
            let window_id = self.ivars().window;
            let Some(view) = self.view() else {
                return;
            };
            // Pin the content view to the safe area so widget frames never
            // underlap the status bar, notch, or home indicator, and report
            // the safe-area size as the window's content size.
            let bounds = view.bounds();
            let insets = view.safeAreaInsets();
            let content_frame = CGRect::new(
                CGPoint::new(insets.left, insets.top),
                CGSize::new(
                    (bounds.size.width - insets.left - insets.right).max(0.0),
                    (bounds.size.height - insets.top - insets.bottom).max(0.0),
                ),
            );
            {
                let windows = state.windows.borrow();
                if let Some(entry) = windows.get(&window_id) {
                    entry.content.setFrame(content_frame);
                }
            }
            state.dispatch(Event::WindowResized {
                window: WindowId(window_id),
                width: content_frame.size.width as f32,
                height: content_frame.size.height as f32,
            });
        }
    }
);

impl RootViewController {
    fn new(mtm: MainThreadMarker, ivars: RootControllerIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: UIViewController's plain `init` is a valid designated
        // initializer for a programmatically created controller (no nib).
        unsafe { msg_send![super(this), init] }
    }
}

/// Ivars of [`AppDelegate`]. The delegate owns the backend state for the
/// process lifetime (UIApplication retains its delegate).
struct DelegateIvars {
    state: RefCell<Option<Rc<Shared>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; AppDelegate does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumAppDelegate"]
    #[ivars = DelegateIvars]
    struct AppDelegate;

    impl AppDelegate {
        // UIApplicationMain instantiates the delegate via alloc/init, so the
        // ivars must be installed in `init` itself.
        #[unsafe(method_id(init))]
        fn init(this: Allocated<Self>) -> Retained<Self> {
            let this = this.set_ivars(DelegateIvars {
                state: RefCell::new(None),
            });
            // SAFETY: calling NSObject's designated initializer.
            unsafe { msg_send![super(this), init] }
        }
    }

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl UIApplicationDelegate for AppDelegate {
        #[unsafe(method(application:didFinishLaunchingWithOptions:))]
        fn did_finish_launching(
            &self,
            _application: &UIApplication,
            _launch_options: Option<&NSDictionary<UIApplicationLaunchOptionsKey, AnyObject>>,
        ) -> bool {
            let mtm = self.mtm();
            let core = PENDING_CORE
                .with(|slot| slot.borrow_mut().take())
                .expect("IosBackend::run stores the UiCore before UIApplicationMain");
            let state = Shared::new(core, mtm);
            *self.ivars().state.borrow_mut() = Some(state.clone());

            // Contract order: measurer was installed in run(); now build the
            // UI, apply the initial batch, then show the window(s). The
            // first layout pass delivers the real safe-area size via
            // WindowResized.
            let batch = state.core.init();
            state.dispatching.set(true);
            state.apply(batch);
            state.dispatching.set(false);
            state.show_windows();
            true
        }
    }
);

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// The iOS (UIKit) backend.
///
/// Drives an Aluminium [`UiCore`] with real UIKit controls. Construct one and
/// pass it to [`App::run_with`], or use the [`launch`] convenience wrapper.
///
/// Note that on iOS [`Backend::run`] **never returns**: it enters
/// `UIApplicationMain`, which owns the process for its remaining lifetime.
#[derive(Debug, Default)]
pub struct IosBackend {
    _priv: (),
}

impl IosBackend {
    /// Create the backend. There is nothing to configure; window geometry,
    /// scale factors, and process lifetime are all owned by iOS.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Backend for IosBackend {
    /// Take over the main thread and run the app under `UIApplicationMain`.
    ///
    /// # Errors
    ///
    /// Returns [`AluError::Backend`] when called off the main thread — the
    /// only failure that can be observed, since `UIApplicationMain` never
    /// returns.
    fn run(self, core: UiCore) -> Result<(), AluError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            AluError::Backend("IosBackend::run must be called on the main thread".into())
        })?;
        core.set_measurer(UiKitMeasurer::new());
        PENDING_CORE.with(|slot| *slot.borrow_mut() = Some(core));
        let delegate_class = NSString::from_class(AppDelegate::class());
        // Never returns; the delegate picks the core up from PENDING_CORE.
        UIApplication::main(None, Some(&delegate_class), mtm)
    }
}

/// Run an Aluminium [`App`] as this process's iOS application. Never returns.
///
/// This is the integration point for iOS app shells. Call it from whatever
/// entry point your packaging produces:
///
/// * **cargo-mobile2** — from the generated mobile entry point (or a plain
///   `fn main()` when the template runs your Rust `main` directly):
///
///   ```ignore
///   fn main() {
///       aluminium_mobile::launch(build_app());
///   }
///   ```
///
/// * **xcodegen / hand-rolled Xcode project linking a Rust static library** —
///   export a C symbol and call it from a minimal `main.m`:
///
///   ```ignore
///   #[no_mangle]
///   pub extern "C" fn aluminium_main() {
///       aluminium_mobile::launch(build_app());
///   }
///   ```
///
///   ```objc
///   // main.m
///   extern void aluminium_main(void);
///   int main(int argc, char *argv[]) { aluminium_main(); }
///   ```
///
/// The app's `Info.plist` must not declare a `UIApplicationSceneManifest`;
/// this backend uses the classic app-delegate lifecycle.
///
/// # Panics
///
/// Panics when the app has no windows or when called off the main thread —
/// both unrecoverable setup errors in an iOS app shell, where there is no
/// caller to return an error to.
pub fn launch(app: App) -> ! {
    match app.run_with(IosBackend::new()) {
        // UIApplicationMain never returns, so neither does run_with on
        // success.
        Ok(()) => unreachable!("UIApplicationMain returned"),
        Err(err) => panic!("aluminium-mobile failed to launch: {err}"),
    }
}
