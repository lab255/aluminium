//! The UIKit backend: real `UILabel`/`UIButton`/`UITextField`/`UISwitch`/
//! `UISlider`/`UIScrollView`/`UITextView`/`UIImageView`/`UIProgressView`/
//! pop-up-`UIButton`/`UIStepper` controls driven by the Aluminium protocol.
//!
//! # Structure
//!
//! * [`IosBackend`] implements [`Backend`]. `run` stores the [`UiCore`] in a
//!   thread-local, installs a UIKit text measurer, and enters
//!   `UIApplicationMain` (which never returns on iOS).
//! * `AluminiumAppDelegate` (the `UIApplicationDelegate`) names
//!   `AluminiumSceneDelegate` as the delegate of every scene. When the first
//!   scene connects, that delegate picks the core back up, applies the
//!   initial mutation batch, and shows the window(s). UIKit stops an app
//!   built with the iOS 27 SDK that does not use scenes.
//! * There is one scene. If the system disconnects it and connects a new one,
//!   the windows move to the new one with their state. Any other scene (an
//!   external display's, or a second one while the first is connected) is
//!   left empty.
//! * Each `CreateWindow` becomes a `UIWindow` filling the scene, whose root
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
//! * **On-screen keyboard**: a keyboard docked at the bottom of the window
//!   shortens the content view, and the core gets the smaller height as a
//!   `WindowResized`. The protocol has no separate keyboard inset.
//! * **`Mutation::Quit`** stops timers and preference observations. The
//!   OS owns process lifetime and UIKit continues to run.
//! * **`CloseWindow`** removes the `UIWindow` and makes the newest window left
//!   key; the process keeps running, matching the point above.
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
//! * **Switch** — a bare `UISwitch`. Its native 51×31 pt footprint cannot be
//!   resized, so a plain container view owns the protocol frame (54×24 by
//!   default) and the switch is scaled (affine transform) and centered
//!   inside it — the same trick as the composed checkbox's mini-switch,
//!   with the scale derived from the frame instead of fixed.
//! * **RadioGroup** — one logical widget with one id: a container `UIView`
//!   holding one system `UIButton` per item, with SF Symbol `circle` /
//!   `inset.filled.circle` images as the radio glyphs. UIKit has no radio
//!   grouping, so selection is fully managed here: `Items`/`Selected`
//!   rebuild/update the rows silently (keep/clamp the selection per the
//!   select rules) and only a user tap on a row emits `SelectionChanged`.
//!   Row placement is mechanical per the contract: pitch = frame height /
//!   item count, each row a full-width button with left-aligned content.
//! * **NumberInput** — a `UITextField` + `UIStepper` composite in a
//!   container view; the stepper owns the min/max/step/value state (it
//!   clamps on every set, and dims its arrows at the bounds so no event
//!   fires for a no-op step). Arrow taps mirror the stepped value into the
//!   field and emit `ValueChanged`; typed edits commit on Return or focus
//!   loss — parseable input is clamped and emitted, unparseable input
//!   reverts the display to the last committed value and emits nothing.
//! * **Divider** — a plain `UIView` filled with the platform separator
//!   color. The 1 pt frame the core sends *is* the line, so both
//!   orientations render identically and a frame flip needs no restyle.
//! * **WebView** — a `WKWebView`, in `web_view.rs`, over the code shared with
//!   macOS (`aluminium-apple-web`). While the focus is in a page, the keyboard
//!   does not shorten the window: WebKit moves the page itself.
//! * **Programmatic prop sets never echo events**: UIKit does not fire
//!   `UIControlEvents` for programmatic `setText:`/`setOn:animated:`/
//!   `setValue:` — `UIStepper` included, for its value, range, and step
//!   setters — so no suppression flag is needed for props. The same holds
//!   for `UITextView`'s delegate — `textViewDidChange:` is only sent for
//!   user-initiated edits, not programmatic `setText:`. A re-entrancy guard
//!   still protects `handle_event` against a hypothetical synchronous layout
//!   pass occurring while a batch is being applied.

mod composition;
mod dialog;
mod driver;
mod events;
mod input;
mod kept_focus;
mod prompt;
mod web_view;

pub use driver::{run_tests, IosTestDriver, PageDialogPlaces, PageDialogSnapshot, PromptInput};

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use crate::rules::{self, SceneUse, ScreenRect};
use aluminium_core::protocol::UntoldValues;
use aluminium_core::{
    AluError, App, Appearance, Backend, Capabilities, ColorValue, Event, ImageFit, Mutation,
    NativeParent, Prop, Rect, Rgba, Size, TextAlign, TextMeasurer, TextStyle, UiCore, WidgetId,
    WidgetKind, WindowId,
};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::{CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol,
    NSString, NSValue,
};
use objc2_ui_kit::{
    NSFontAttributeName, NSLineBreakMode, NSObjectUIAccessibility, NSStringDrawingOptions,
    NSStringNSExtendedStringDrawing, NSTextAlignment, NSValueUIGeometryExtensions,
    UIAccessibilityIdentification, UIAction, UIActivityIndicatorView, UIApplication,
    UIApplicationDelegate, UIButton, UIButtonType, UIColor, UIControl,
    UIControlContentHorizontalAlignment, UIControlEvents, UIControlState, UICoordinateSpace,
    UIEdgeInsets, UIFont, UIImage, UIImageView, UIKeyboardFrameEndUserInfoKey, UIKeyboardType,
    UIKeyboardWillChangeFrameNotification, UILabel, UIMenu, UIMenuElement, UIMenuElementState,
    UIProgressView, UIScene, UISceneConfiguration, UISceneConnectionOptions, UISceneDelegate,
    UISceneSession, UIScrollView, UIScrollViewDelegate, UISlider, UIStepper, UISwitch,
    UITextBorderStyle, UITextField, UITextFieldTextDidBeginEditingNotification,
    UITextFieldTextDidEndEditingNotification, UITextView, UITextViewDelegate,
    UITextViewTextDidBeginEditingNotification, UITextViewTextDidEndEditingNotification,
    UITraitEnvironment, UIView, UIViewContentMode, UIViewController, UIWindow, UIWindowScene,
    UIWindowSceneDelegate, UIWindowSceneSessionRoleApplication,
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

/// `UISwitch`'s fixed native footprint (UIKit ignores frame sizes for it).
/// A standalone `Switch` is scaled by `frame / native` (capped at 1×) and
/// centered in its protocol frame, which defaults to 54×24 logical points.
const SWITCH_NATIVE_W: CGFloat = 51.0;
const SWITCH_NATIVE_H: CGFloat = 31.0;

/// Gap between a `NumberInput`'s text field and its trailing `UIStepper`.
const NUMBER_STEPPER_GAP: CGFloat = 8.0;

const NO_INSETS: UIEdgeInsets = UIEdgeInsets {
    top: 0.0,
    left: 0.0,
    bottom: 0.0,
    right: 0.0,
};

/// Leading inset shifting a radio row's title clear of its glyph image
/// (UIButton renders image and title with no spacing by default).
const RADIO_TITLE_GAP: CGFloat = 4.0;

/// What starts when the first scene connects.
enum Pending {
    /// The app [`Backend::run`] was given.
    App(UiCore),
    /// The tests [`run_tests`] was given, which start apps of their own.
    Tests(Box<dyn FnOnce()>),
}

thread_local! {
    /// Hands what to start to the first scene's delegate, which UIKit
    /// instantiates for us inside `UIApplicationMain`.
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };

    /// The running backend, from the first scene on. UIKit makes a new scene
    /// delegate per scene, so none of them can own it. Leaked: `exit` runs
    /// this thread's destructors, which must not release UIKit objects while
    /// the process is being torn down.
    static RUNNING: Cell<Option<&'static Rc<Shared>>> = const { Cell::new(None) };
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
        // TODO: use monospacedDigitSystemFont for MonoDigits. Until then the
        // UIKit backend intentionally falls back to the System font.
        let key = (style.size.to_bits(), style.is_bold());
        if let Some(font) = self.fonts.borrow().get(&key) {
            return font.clone();
        }
        let font = if style.is_bold() {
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
    /// Bare toggle: `container` owns the protocol frame, the fixed-size
    /// native switch is scaled/centered inside it (see the module notes).
    Switch {
        container: Retained<UIView>,
        switch_: Retained<UISwitch>,
    },
    /// One logical widget: a container with one system `UIButton` per item
    /// (SF Symbol radio glyphs) and backend-managed exclusive selection.
    RadioGroup {
        container: Retained<UIView>,
        /// One button per item, in item order; rebuilt on `Items`.
        rows: RefCell<Vec<Retained<UIButton>>>,
        /// Mirror of the option list, for clamping `Selected` applications.
        items: RefCell<Vec<String>>,
        /// Current selection index (0 for an empty list).
        selected: Cell<usize>,
        /// Mirrored so rebuilt rows inherit the current enabled state.
        enabled: Cell<bool>,
    },
    /// Spin box: text field + trailing stepper. The stepper owns the
    /// protocol's `Value`/`Range`/`Step` state — it clamps on every set —
    /// and the field displays the committed value.
    NumberInput {
        container: Retained<UIView>,
        field: Retained<UITextField>,
        stepper: Retained<UIStepper>,
    },
    /// Separator-colored hairline; the 1 pt frame is the line itself, in
    /// either orientation.
    Divider(Retained<UIView>),
    /// A `WKWebView` and its state.
    WebView(Box<web_view::WebView>),
    /// Stand-in for a widget kind this backend does not implement: an empty
    /// view, so frames, props and destroy for its id stay valid.
    Placeholder(Retained<UIView>),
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
            NativeWidget::Switch { container, .. } => container,
            NativeWidget::RadioGroup { container, .. } => container,
            NativeWidget::NumberInput { container, .. } => container,
            NativeWidget::Divider(v) => v,
            NativeWidget::WebView(web) => &web.view,
            NativeWidget::Placeholder(v) => v,
        }
    }
}

/// One native widget plus the font state needed to recompose `UIFont`s when
/// `FontSize`/`Bold` arrive independently.
struct WidgetEntry {
    input: input::Input,
    edit: composition::Edit,
    kind: WidgetKind,
    native: NativeWidget,
    font_size: f32,
    bold: bool,
}

/// One `CreateWindow` result: the window, its root controller, and the
/// safe-area-pinned content view that hosts `NativeParent::Window` widgets.
struct WindowEntry {
    appearance: Cell<aluminium_core::WindowAppearance>,
    reported: Cell<Option<Appearance>>,
    window: Retained<UIWindow>,
    controller: Retained<RootViewController>,
    content: Retained<UIView>,
    /// Whether it has been shown: a window is, after the batch that made it.
    shown: Cell<bool>,
}

/// All backend state, shared (via `Rc`) between the app delegate, the view
/// controllers, and the event proxy. Main-thread only, like the core.
struct Shared {
    repeat: RefCell<Option<input::Repeat>>,
    focused: Cell<Option<WidgetId>>,
    pending_focus: Cell<Option<WidgetId>>,
    modal_changes: aluminium_core::modals::ModalChanges,
    pending_window: Cell<Option<WindowId>>,
    /// What pages ask the user, in order; the first of a window is shown.
    page_dialogs: RefCell<Vec<Rc<dialog::PageDialog>>>,
    /// A timer is to look at them.
    page_dialogs_due: Cell<bool>,
    /// What had the focus before a page's `prompt`.
    kept_focus: kept_focus::KeptFocus,
    /// What had the keyboard before a dialog of the app's.
    set_aside: kept_focus::SetAside,
    /// A `prompt` is taking it right now.
    taking_focus: Cell<bool>,
    timers: RefCell<HashMap<u64, Retained<objc2_foundation::NSTimer>>>,
    system_appearance: Cell<Option<Appearance>>,
    core: UiCore,
    mtm: MainThreadMarker,
    /// The connected scene, which new windows are created in. `None` between
    /// the system disconnecting one and connecting the next.
    scene: RefCell<Option<Retained<UIWindowScene>>>,
    widgets: RefCell<HashMap<u64, WidgetEntry>>,
    windows: RefCell<HashMap<u32, WindowEntry>>,
    /// Each widget's outer view, plus target-action senders inside it.
    /// Used for keyboard order and for mapping actions back to widgets.
    by_ptr: RefCell<HashMap<usize, WidgetId>>,
    /// The single target-action receiver all controls point at.
    proxy: RefCell<Option<Retained<EventProxy>>>,
    pending_events: RefCell<VecDeque<Event>>,
    /// The user's values and texts among them, which win over what the core
    /// writes to the same controls meanwhile.
    untold: RefCell<UntoldValues>,
    /// Re-entrancy guard: `handle_event` must never be called while a batch
    /// is being applied. Events received meanwhile remain in `pending_events`
    /// for the outer pump to deliver after the current batch.
    dispatching: Cell<bool>,
    /// Started by [`IosTestDriver`]: a window has the size the app asks for,
    /// at the scene's origin, and all of it is content.
    test_driver: bool,
    /// How many events the core has been given, for the test driver to see
    /// whether anything happened.
    dispatches: Cell<u64>,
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

/// The system font for a stored (size, bold) widget font state.
fn ui_font(size: f32, bold: bool) -> Retained<UIFont> {
    if bold {
        UIFont::boldSystemFontOfSize(size as CGFloat)
    } else {
        UIFont::systemFontOfSize(size as CGFloat)
    }
}

/// Format a `NumberInput` value per the contract: a plain decimal without
/// trailing zeros (`5`, `2.5`). Rust's shortest-roundtrip `f64` `Display`
/// does exactly that and never uses scientific notation.
fn format_number(value: f64) -> String {
    value.to_string()
}

/// `field.setKeyboardType(kind)`.
fn set_keyboard_type(field: &UITextField, kind: UIKeyboardType) {
    // SAFETY: it takes an NSInteger enum, this one.
    unsafe { set_text_trait(field, sel!(setKeyboardType:), kind.0) };
}

/// Set one of `field`'s text input traits. UITextField answers them by
/// forwarding them, so its class has no such method, and in debug builds
/// objc2's own setters panic for that reason.
///
/// # Safety
///
/// `setter` must be a void method of `UITextInputTraits` that takes one
/// NSInteger enum, with `value` as a value.
unsafe fn set_text_trait(field: &UITextField, setter: Sel, value: isize) {
    type Send = unsafe extern "C-unwind" fn(*const UITextField, Sel, isize);
    // SAFETY: the signature the caller promises, of a method UITextField
    // documents it answers.
    unsafe {
        let send: Send = std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
        send(field, setter, value);
    }
}

/// Show `value` in a `NumberInput`'s field. Programmatic `setText:` fires no
/// control events, so this never echoes.
fn set_number_text(field: &UITextField, value: f64) {
    field.setText(Some(&NSString::from_str(&format_number(value))));
}

/// Parse a typed `NumberInput` commit. A lone comma is accepted as the
/// decimal separator (several international keyboards have no period key);
/// non-finite results (`inf`, `nan`) are rejected like any other
/// unparseable input.
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let dotted;
    let text = if !text.contains('.') && text.matches(',').count() == 1 {
        dotted = text.replace(',', ".");
        &dotted
    } else {
        text
    };
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

/// The SF Symbol for a radio row's glyph. The selected glyph's name has
/// varied across SF Symbols releases, so fall back through the aliases; a
/// completely unknown name renders as a glyph-less row rather than failing.
fn radio_glyph(on: bool) -> Option<Retained<UIImage>> {
    if !on {
        return UIImage::systemImageNamed(&NSString::from_str("circle"));
    }
    [
        "inset.filled.circle",
        "circle.inset.filled",
        "largecircle.fill.circle",
    ]
    .iter()
    .find_map(|name| UIImage::systemImageNamed(&NSString::from_str(name)))
}

/// Point every row's image at its current on/off glyph. Purely visual —
/// never emits anything.
fn update_radio_glyphs(rows: &[Retained<UIButton>], selected: usize) {
    for (index, row) in rows.iter().enumerate() {
        row.setImage_forState(
            radio_glyph(index == selected).as_deref(),
            UIControlState::Normal,
        );
    }
}

impl Shared {
    fn new(
        core: UiCore,
        scene: Retained<UIWindowScene>,
        test_driver: bool,
        mtm: MainThreadMarker,
    ) -> Rc<Self> {
        let shared = Rc::new(Shared {
            repeat: RefCell::default(),
            focused: Cell::new(None),
            pending_focus: Cell::new(None),
            modal_changes: Default::default(),
            pending_window: Cell::new(None),
            page_dialogs: RefCell::default(),
            page_dialogs_due: Cell::new(false),
            kept_focus: RefCell::default(),
            set_aside: RefCell::default(),
            taking_focus: Cell::new(false),
            timers: RefCell::default(),
            system_appearance: Cell::new(test_driver.then_some(Appearance::Light)),
            core,
            mtm,
            scene: RefCell::new(Some(scene)),
            widgets: RefCell::new(HashMap::new()),
            windows: RefCell::new(HashMap::new()),
            by_ptr: RefCell::new(HashMap::new()),
            proxy: RefCell::new(None),
            pending_events: RefCell::new(VecDeque::new()),
            untold: RefCell::default(),
            dispatching: Cell::new(false),
            test_driver,
            dispatches: Cell::new(0),
        });
        let proxy = EventProxy::new(mtm, Rc::downgrade(&shared));
        *shared.proxy.borrow_mut() = Some(proxy);
        shared
    }

    /// Start `core` in `scene` and make it the running app.
    fn start(
        core: UiCore,
        scene: Retained<UIWindowScene>,
        test_driver: bool,
        mtm: MainThreadMarker,
    ) -> &'static Rc<Self> {
        let state: &'static Rc<Shared> =
            Box::leak(Box::new(Shared::new(core, scene, test_driver, mtm)));
        RUNNING.set(Some(state));
        state.install_sources();

        // Contract order: the measurer is installed already; now build the
        // UI, apply the initial batch, then show the window(s). The first
        // layout pass delivers the real safe-area size via WindowResized.
        let batch = state.core.init();
        state.dispatching.set(true);
        state.apply(batch);
        state.show_new_windows();
        state.report_environment();
        state.dispatching.set(false);
        state.pump();
        state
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
        self.untold.borrow_mut().queued(&event);
        self.pending_events.borrow_mut().push_back(event);
        self.pump();
    }

    fn pump(self: &Rc<Self>) {
        if self.dispatching.replace(true) {
            return;
        }
        loop {
            let event = self.pending_events.borrow_mut().pop_front();
            let Some(mut event) = event else {
                // Apply focus after showing windows. Let the core handle
                // any loss first, including a newer request from on_focus.
                if self.scene.borrow().is_some() {
                    if let Some(id) = self.pending_focus.take() {
                        if self.can_focus(id) && self.focused.get().is_some_and(|old| old != id) {
                            self.pending_focus.set(Some(id));
                            self.lose_focus(self.focused.get().unwrap());
                        } else {
                            self.focus(id);
                        }
                        continue;
                    }
                }
                self.keep_in_reach();
                // A field says what was typed as it loses the keyboard.
                if !self.pending_events.borrow().is_empty() {
                    continue;
                }
                break;
            };
            self.dispatches.set(self.dispatches.get() + 1);
            // Every event is told.
            let shows = self.untold.borrow_mut().told(&mut event);
            if let Some(shows) = shows {
                self.apply(vec![shows]);
            }
            let batch = self.core.handle_event(event);
            self.apply(batch);
            self.show_new_windows();
        }
        self.dispatching.set(false);
    }

    /// Apply one mutation batch, strictly in order.
    fn apply(self: &Rc<Self>, batch: Vec<Mutation>) {
        let mut reveal = Vec::new();
        for mutation in batch {
            // The user's value is newer, though the core has yet to hear it.
            if self.untold.borrow_mut().holds_back(&mutation) {
                continue;
            }
            match mutation {
                Mutation::CreateWindow {
                    window,
                    title,
                    width,
                    height,
                    appearance,
                    background,
                    ..
                } => {
                    // iOS dictates window geometry: requested/min sizes are
                    // ignored, the window covers the screen, and the real
                    // safe-area size reaches the core via WindowResized on
                    // the first layout pass.
                    self.create_window(window, &title);
                    self.set_appearance(window, appearance);
                    self.set_background(window, background);
                    if self.test_driver {
                        self.set_window_size(window, width, height);
                    }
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
                    before,
                    ..
                } => {
                    self.create_widget(id, kind, parent, before);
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
                Mutation::FocusWindow { window } => self.pending_window.set(Some(window)),
                Mutation::Focus { id } => self.pending_focus.set(Some(id)),
                Mutation::Destroy { id } => self.destroy_widget(id),
                Mutation::DecideNavigation {
                    id,
                    navigation,
                    allow,
                } => self.decide_navigation(id, navigation, allow),
                Mutation::PostWebMessage { id, message } => self.post_web_message(id, message),
                Mutation::ReloadWebView { id } => self.reload_web_view(id),
                Mutation::CloseWindow { window } => {
                    self.cancel_page_dialogs_in(window);
                    // Out of the map first: UIKit may call back.
                    let closed = self.windows.borrow_mut().remove(&window.0);
                    if let Some(entry) = closed {
                        entry.window.setHidden(true);
                        // The event being handled may come from inside it.
                        let _ = Retained::autorelease_ptr(entry.window);
                        let _ = Retained::autorelease_ptr(entry.controller);
                        if let Some((_, next)) = self.shown_windows().last() {
                            next.makeKeyWindow();
                        }
                    } else {
                        debug_assert!(false, "CloseWindow for unknown {window:?}");
                    }
                }
                // UIKit owns the process lifetime even after the core quits.
                Mutation::Quit => self.stop_sources(),
                Mutation::ShowFileDialog { id, .. } => {
                    // TODO: implement UIDocumentPickerViewController and
                    // dispatch FileDialogCompleted from its delegate.
                    self.dispatch(Event::FileDialogCompleted { id, path: None });
                }
                Mutation::SetWindowAppearance { window, appearance } => {
                    self.set_appearance(window, appearance)
                }
                Mutation::SetWindowBackground { window, background } => {
                    self.set_background(window, background)
                }
                Mutation::StartTimer { id, ms } => self.start_timer(id, ms),
                Mutation::StopTimer { id } => self.stop_timer(id),
                Mutation::ScrollToVisible { id } => reveal.push(id),
                Mutation::Reorder { id, before } => {
                    // Moving a responder can synchronously end editing.
                    let (view, next) = {
                        let widgets = self.widgets.borrow();
                        let view = |id: WidgetId| {
                            widgets
                                .get(&id.0)
                                .map(|w| Retained::<UIView>::from(w.native.view()))
                        };
                        (view(id), before.and_then(view))
                    };
                    if let Some(view) = view {
                        if let Some(parent) = view.superview() {
                            if let Some(next) = next {
                                parent.insertSubview_belowSubview(&view, &next);
                            } else {
                                parent.bringSubviewToFront(&view);
                            }
                        }
                    }
                }
                other => aluminium_core::unhandled!("uikit", "Mutation", &other),
            }
        }
        // Before the app is told anything.
        self.note_modals();
        self.reconcile_focus();
        self.leave_hidden_pages();
        for id in reveal {
            self.scroll_to_visible(id);
        }
    }

    fn create_window(self: &Rc<Self>, id: WindowId, title: &str) {
        let mtm = self.mtm;
        let scene = self.scene.borrow().clone();
        let window = input::AppWindow::make(mtm, scene.as_deref());
        let controller = RootViewController::new(
            mtm,
            RootControllerIvars {
                state: Rc::downgrade(self),
                window: id.0,
                keyboard: Cell::new(CGRect::ZERO),
                overlap: Cell::new(0.0),
                scale: Cell::new(1.0),
                size: Cell::new(None),
            },
        );
        // SAFETY: the controller implements the selectors for these
        // notifications; the centre does not retain it, and stops sending
        // when it is deallocated.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &controller,
                sel!(keyboardWillChangeFrame:),
                Some(UIKeyboardWillChangeFrameNotification),
                None,
            );
            // With the keyboard up, the focus can go between a native field
            // and a page without the keyboard's frame changing.
            for name in [
                UITextFieldTextDidBeginEditingNotification,
                UITextFieldTextDidEndEditingNotification,
                UITextViewTextDidBeginEditingNotification,
                UITextViewTextDidEndEditingNotification,
            ] {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &controller,
                    sel!(focusMoved:),
                    Some(name),
                    None,
                );
            }
        }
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
                shown: Cell::new(false),
                appearance: Cell::new(aluminium_core::WindowAppearance::System),
                reported: Cell::new(None),
            },
        );
    }

    /// Give a window a size of its own (the test driver only).
    fn set_window_size(&self, id: WindowId, width: f32, height: f32) {
        let window = self.windows.borrow().get(&id.0).map(|w| w.window.clone());
        if let Some(window) = window {
            window.setFrame(cg_rect(Rect::new(0.0, 0.0, width, height)));
        }
    }

    fn create_widget(
        self: &Rc<Self>,
        id: WidgetId,
        kind: WidgetKind,
        parent: NativeParent,
        before: Option<WidgetId>,
    ) {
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
                NativeWidget::Button(button)
            }
            WidgetKind::TextInput => {
                let field = composition::Field::make(mtm);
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
                self.by_ptr.borrow_mut().insert(ptr_key(&switch_), id);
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
                NativeWidget::Slider(slider)
            }
            WidgetKind::Scroll => {
                let scroll = UIScrollView::initWithFrame(UIScrollView::alloc(mtm), CGRect::ZERO);
                NativeWidget::Scroll(scroll)
            }
            WidgetKind::TextArea => {
                let view = composition::Area::make(mtm);
                // Edits arrive through the delegate rather than
                // target-action: UITextView is not a UIControl. The proxy
                // conforms to UITextViewDelegate; textViewDidChange: →
                // TextEdited (user edits only — programmatic setText: does
                // not call the delegate).
                // SAFETY: the delegate is stored as a weak reference; the
                // proxy is retained by `Shared` for the app's lifetime.
                unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*proxy))) };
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
            WidgetKind::Switch => {
                // UIKit pins UISwitch to 51×31 pt regardless of frame, so a
                // plain container owns the protocol frame and set_frame
                // scales/centers the switch inside it.
                let container = UIView::new(mtm);
                let switch_ = UISwitch::initWithFrame(UISwitch::alloc(mtm), CGRect::ZERO);
                container.addSubview(&switch_);
                // SAFETY: as above; the proxy implements the selector (the
                // same handler serves the composed checkbox's switch — both
                // resolve the sender through by_ptr and emit Toggled).
                unsafe {
                    switch_.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(switchToggled:),
                        UIControlEvents::ValueChanged,
                    );
                }
                self.by_ptr.borrow_mut().insert(ptr_key(&switch_), id);
                NativeWidget::Switch { container, switch_ }
            }
            WidgetKind::RadioGroup => {
                // The rows are built when the Items prop arrives (the core
                // guarantees Items precedes Selected within Create props).
                let container = UIView::new(mtm);
                NativeWidget::RadioGroup {
                    container,
                    rows: RefCell::new(Vec::new()),
                    items: RefCell::new(Vec::new()),
                    selected: Cell::new(0),
                    enabled: Cell::new(true),
                }
            }
            WidgetKind::NumberInput => {
                let container = UIView::new(mtm);
                let field = UITextField::new(mtm);
                field.setBorderStyle(UITextBorderStyle::RoundedRect);
                // NumbersAndPunctuation rather than DecimalPad: the decimal
                // pad has no minus key, which would make negative ranges
                // untypeable.
                set_keyboard_type(&field, UIKeyboardType::NumbersAndPunctuation);
                let stepper = UIStepper::initWithFrame(UIStepper::alloc(mtm), CGRect::ZERO);
                // Adopt the native footprint (~94×32 pt); set_frame reads
                // these bounds back to scale/center the stepper.
                stepper.sizeToFit();
                container.addSubview(&field);
                container.addSubview(&stepper);
                // SAFETY: as above; the proxy implements all three
                // selectors.
                unsafe {
                    stepper.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(stepperChanged:),
                        UIControlEvents::ValueChanged,
                    );
                    // Typed edits commit when editing ends (focus loss).
                    field.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(numberCommitted:),
                        UIControlEvents::EditingDidEnd,
                    );
                    // Registering for EditingDidEndOnExit is what makes the
                    // Return key dismiss the keyboard; that ends editing and
                    // lands in numberCommitted: above, so the action body
                    // itself is empty.
                    field.addTarget_action_forControlEvents(
                        Some(target),
                        sel!(numberReturnPressed:),
                        UIControlEvents::EditingDidEndOnExit,
                    );
                }
                // Show the stepper's default (0) until the Create props'
                // Range/Value applications refresh it.
                set_number_text(&field, stepper.value());
                let mut by_ptr = self.by_ptr.borrow_mut();
                by_ptr.insert(ptr_key(&field), id);
                by_ptr.insert(ptr_key(&stepper), id);
                NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                }
            }
            WidgetKind::Divider => {
                // The frame the core sends is already the 1 pt line (thick
                // along the parent stack's axis, stretched across it), so a
                // separator-colored fill renders both orientations and a
                // SetFrame that flips the axis needs no restyling.
                let view = UIView::new(mtm);
                view.setBackgroundColor(Some(&UIColor::separatorColor()));
                view.setUserInteractionEnabled(false);
                NativeWidget::Divider(view)
            }
            WidgetKind::WebView => web_view::create(self, id),
            WidgetKind::Surface | WidgetKind::SecureInput => {
                // A plain view hosts a Surface's children.
                NativeWidget::Placeholder(UIView::new(mtm))
            }
            other => {
                aluminium_core::unhandled!("uikit", "WidgetKind", &other);
                NativeWidget::Placeholder(UIView::new(mtm))
            }
        };

        if let NativeWidget::TextInput(field) | NativeWidget::NumberInput { field, .. } = &native {
            // SAFETY: the shared event proxy implements both actions.
            unsafe {
                field.addTarget_action_forControlEvents(
                    Some(target),
                    sel!(editingBegan:),
                    UIControlEvents::EditingDidBegin,
                );
                field.addTarget_action_forControlEvents(
                    Some(target),
                    sel!(editingEnded:),
                    UIControlEvents::EditingDidEnd,
                );
            }
        }

        // Attach to the native parent. Subviews of a UIScrollView live in
        // its content coordinate space (frames unaffected by scrolling),
        // which is exactly the protocol's ScrollContent space.
        {
            let windows = self.windows.borrow();
            let widgets = self.widgets.borrow();
            let parent_view: Option<&UIView> = match parent {
                NativeParent::Window(w) => match windows.get(&w.0) {
                    Some(entry) => Some(&entry.content),
                    None => {
                        debug_assert!(false, "widget {id} created in unknown window {w:?}");
                        return;
                    }
                },
                NativeParent::ScrollContent(s) => match widgets.get(&s.0).map(|e| &e.native) {
                    Some(NativeWidget::Scroll(scroll)) => Some(scroll),
                    _ => {
                        debug_assert!(false, "widget {id} created in unknown scroll {s}");
                        return;
                    }
                },
                NativeParent::SurfaceContent(s) => match widgets.get(&s.0) {
                    Some(entry) => Some(entry.native.view()),
                    None => {
                        debug_assert!(false, "widget {id} created in unknown surface {s}");
                        return;
                    }
                },
                other => {
                    // Left detached: the id stays valid but nothing shows.
                    aluminium_core::unhandled!("uikit", "NativeParent", &other);
                    None
                }
            };
            if let Some(parent_view) = parent_view {
                if let Some(next) = before.and_then(|id| widgets.get(&id.0)) {
                    parent_view.insertSubview_belowSubview(native.view(), next.native.view());
                } else {
                    parent_view.addSubview(native.view());
                }
            }
        }

        self.by_ptr.borrow_mut().insert(ptr_key(native.view()), id);
        let default_style = TextStyle::default();
        let mut widgets = self.widgets.borrow_mut();
        widgets.insert(
            id.0,
            WidgetEntry {
                input: Default::default(),
                edit: Default::default(),
                kind,
                native,
                font_size: default_style.size,
                bold: default_style.is_bold(),
            },
        );
        // UIKit's default control font (17 pt) differs from the core's
        // default text style, which the measurer used for layout. Set the
        // font explicitly so rendering matches measurement; Create props may
        // immediately override it via FontSize/Bold.
        drop(widgets);
        self.update_font(id);
    }

    fn destroy_widget(&self, id: WidgetId) {
        if self.focused.get() == Some(id) {
            self.focused.set(None);
        }
        let Some(mut entry) = self.widgets.borrow_mut().remove(&id.0) else {
            debug_assert!(false, "Destroy for unknown widget {id}");
            return;
        };
        {
            let mut by_ptr = self.by_ptr.borrow_mut();
            by_ptr.remove(&ptr_key(entry.native.view()));
            match &entry.native {
                NativeWidget::Checkbox { switch_, .. } | NativeWidget::Switch { switch_, .. } => {
                    by_ptr.remove(&ptr_key(switch_));
                }
                NativeWidget::RadioGroup { rows, .. } => {
                    for row in rows.borrow().iter() {
                        by_ptr.remove(&ptr_key(row));
                    }
                }
                NativeWidget::NumberInput { field, stepper, .. } => {
                    by_ptr.remove(&ptr_key(field));
                    by_ptr.remove(&ptr_key(stepper));
                }
                _ => {}
            }
        }
        if let NativeWidget::WebView(web) = &mut entry.native {
            self.cancel_page_dialogs(id, None);
            web.destroy();
        }
        // The by_ptr borrow is dropped before detaching: removing a
        // first-responder text field can synchronously end editing, and the
        // commit handler must be able to borrow by_ptr (it then finds the id
        // already deregistered and bails out).
        //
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
        if let NativeWidget::Switch { switch_, .. } = &entry.native {
            // Scale the fixed-size native switch to fit the frame (54×24 by
            // default) and center it; the cap at 1× means a larger frame
            // just centers the control, per the contract. `center` is in the
            // container's coordinates and is transform-safe.
            let width = frame.width as CGFloat;
            let height = frame.height as CGFloat;
            let scale = (height / SWITCH_NATIVE_H)
                .min(width / SWITCH_NATIVE_W)
                .min(1.0);
            switch_.setTransform(CGAffineTransform {
                a: scale,
                b: 0.0,
                c: 0.0,
                d: scale,
                tx: 0.0,
                ty: 0.0,
            });
            switch_.setCenter(CGPoint::new(width / 2.0, height / 2.0));
        }
        if let NativeWidget::RadioGroup { rows, .. } = &entry.native {
            Self::layout_radio_rows(
                &rows.borrow(),
                frame.width as CGFloat,
                frame.height as CGFloat,
            );
        }
        if let NativeWidget::NumberInput { field, stepper, .. } = &entry.native {
            // Internal composite layout: the stepper keeps its native
            // bounds (sizeToFit at create), scaled down to the frame height
            // and trailing-edge aligned; the field takes the remaining
            // width.
            let width = frame.width as CGFloat;
            let height = frame.height as CGFloat;
            let native = stepper.bounds().size;
            let scale = if native.height > 0.0 {
                (height / native.height).min(1.0)
            } else {
                1.0
            };
            stepper.setTransform(CGAffineTransform {
                a: scale,
                b: 0.0,
                c: 0.0,
                d: scale,
                tx: 0.0,
                ty: 0.0,
            });
            let stepper_w = native.width * scale;
            stepper.setCenter(CGPoint::new(width - stepper_w / 2.0, height / 2.0));
            field.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new((width - stepper_w - NUMBER_STEPPER_GAP).max(0.0), height),
            ));
        }
    }

    /// Place a `RadioGroup`'s row buttons inside its container. Mechanical
    /// per the contract: pitch = height / item count, each row a full-width
    /// button occupying its whole slot (UIButton centers its content
    /// vertically; content is left-aligned at creation).
    fn layout_radio_rows(rows: &[Retained<UIButton>], width: CGFloat, height: CGFloat) {
        let count = rows.len();
        if count == 0 {
            return;
        }
        let pitch = height / count as CGFloat;
        for (index, row) in rows.iter().enumerate() {
            row.setFrame(CGRect::new(
                CGPoint::new(0.0, index as CGFloat * pitch),
                CGSize::new(width, pitch),
            ));
        }
    }

    /// Apply one prop to one widget, ignoring props that don't apply to the
    /// widget's kind (per the backend contract).
    fn apply_prop(self: &Rc<Self>, id: WidgetId, prop: Prop) {
        if let Prop::Hidden(hidden) = prop {
            let view = self
                .widgets
                .borrow()
                .get(&id.0)
                .map(|w| Retained::<UIView>::from(w.native.view()));
            if let Some(view) = view {
                view.setHidden(hidden);
            }
            return;
        }
        if let Prop::Enabled(enabled) = prop {
            if let Some(entry) = self.widgets.borrow_mut().get_mut(&id.0) {
                entry.input.disabled = !enabled;
            }
            // Ending editing calls the field actions synchronously.
            if !enabled && self.focused.get() == Some(id) {
                self.lose_focus(id);
            }
            // Disabling a number field that is being edited ends the edit,
            // which commits it (`numberCommitted:`) before `setEnabled`
            // returns. That reads `widgets`, so nothing is borrowed here.
            let number = match self.widgets.borrow().get(&id.0).map(|e| &e.native) {
                Some(NativeWidget::NumberInput { field, stepper, .. }) => {
                    Some((field.clone(), stepper.clone()))
                }
                _ => None,
            };
            if let Some((field, stepper)) = number {
                field.setEnabled(enabled);
                stepper.setEnabled(enabled);
                return;
            }
        }
        let mut widgets = self.widgets.borrow_mut();
        let Some(entry) = widgets.get_mut(&id.0) else {
            debug_assert!(false, "SetProp for unknown widget {id}");
            return;
        };

        // For a key's role only: UIKit is not told of it yet.
        if let Prop::AccessibilityHidden(hidden) = prop {
            entry.input.unseen = hidden && entry.kind == WidgetKind::Surface;
        }
        match prop {
            Prop::Focusable(value) => {
                entry.input.focusable = value;
                return;
            }
            Prop::Clickable(value) => {
                entry.input.clickable = value;
                return;
            }
            Prop::Modal(value) => {
                entry.input.modal = value;
                return;
            }
            // iPadOS has a focus of its own, which ours is not: no ring is
            // drawn for it.
            Prop::FocusRing(_) => return,
            // No native toolbar: the core draws it in the content, under
            // the modal surface's scrim.
            Prop::ModalToolbar(_) => return,
            Prop::ButtonRole(role) => {
                entry.input.role = Some(role);
                return;
            }
            Prop::TextTabKey(tab) => {
                entry.input.tab_key = tab.known();
                return;
            }
            Prop::KeyEquivalent(key) => {
                entry.input.shortcut = Some(key);
                return;
            }
            // Keep the write borrow through programmatic setText. A nested
            // unmarkText then skips reporting it as input (see composition).
            Prop::Text(ref value) if entry.hold_text(value) => return,
            // Font-affecting props recompose the UIFont from stored state.
            Prop::FontSize(size) => {
                entry.font_size = size;
                drop(widgets);
                self.update_font(id);
                return;
            }
            Prop::Bold(bold) => {
                entry.bold = bold;
                drop(widgets);
                self.update_font(id);
                return;
            }
            // `WebKeys` needs `web_view_keys`, which is off: the core sends none.
            Prop::Url(_) | Prop::MaxRestarts(_) => {
                if let NativeWidget::WebView(web) = &mut entry.native {
                    web_view::apply_prop(web, prop);
                }
                return;
            }
            Prop::AccessibilityIdentifier(identifier) => {
                entry
                    .native
                    .view()
                    .setAccessibilityIdentifier(Some(&NSString::from_str(&identifier)));
                return;
            }
            // Every other prop this backend knows goes to the per-widget
            // matches below, whose `_ => {}` arms ignore props that do not
            // apply to that widget kind (or are not implemented on UIKit
            // yet). A prop added to the protocol after this list is reported
            // here once, instead of vanishing silently in those arms.
            Prop::Text(_)
            | Prop::Placeholder(_)
            | Prop::Checked(_)
            | Prop::Value(_)
            | Prop::Range { .. }
            | Prop::Enabled(_)
            | Prop::TextColor(_)
            | Prop::Wrap(_)
            | Prop::Align(_)
            | Prop::Source(_)
            | Prop::Symbol(_)
            | Prop::ImageTint(_)
            | Prop::Fit(_)
            | Prop::Indeterminate(_)
            | Prop::Items(_)
            | Prop::Selected(_)
            | Prop::Step(_)
            | Prop::Background(_)
            | Prop::BorderColor(_)
            | Prop::BorderWidth(_)
            | Prop::CornerRadius(_)
            | Prop::Material(_)
            | Prop::FontFamily(_)
            | Prop::Hoverable(_) => {}
            other => {
                aluminium_core::unhandled!("uikit", "Prop", &other);
                return;
            }
        }

        match &entry.native {
            NativeWidget::Label(label) => match prop {
                Prop::Text(text) => label.setText(Some(&NSString::from_str(&text))),
                Prop::TextColor(color) => {
                    let ui_color = match color.map(resolve_color) {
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
                Prop::Symbol(name) => {
                    image_view
                        .setImage(UIImage::systemImageNamed(&NSString::from_str(&name)).as_deref());
                }
                Prop::ImageTint(_) => {
                    // TODO: mirror the macOS caller-specified symbol tint.
                }
                Prop::Fit(fit) => {
                    // An unknown fit keeps the current content mode.
                    let mode = match fit {
                        ImageFit::Contain => Some(UIViewContentMode::ScaleAspectFit),
                        ImageFit::Cover => Some(UIViewContentMode::ScaleAspectFill),
                        ImageFit::Stretch => Some(UIViewContentMode::ScaleToFill),
                        other => {
                            aluminium_core::unhandled!("uikit", "ImageFit", &other);
                            None
                        }
                    };
                    if let Some(mode) = mode {
                        image_view.setContentMode(mode);
                    }
                }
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
            NativeWidget::Switch { switch_, .. } => match prop {
                // Programmatic setOn does not fire ValueChanged, so no
                // Toggled echo (contract requirement).
                Prop::Checked(checked) => switch_.setOn_animated(checked, false),
                Prop::Enabled(enabled) => switch_.setEnabled(enabled),
                _ => {}
            },
            NativeWidget::RadioGroup {
                container,
                rows,
                items,
                selected,
                enabled,
            } => match prop {
                Prop::Items(new_items) => {
                    // Keep the selection when its index survives the new
                    // list, otherwise clamp to the last item (first if
                    // empty) — silently: rebuilding the rows never emits
                    // SelectionChanged (only a user tap does).
                    let sel = selected.get().min(new_items.len().saturating_sub(1));
                    selected.set(sel);
                    *items.borrow_mut() = new_items;
                    self.rebuild_radio_rows(
                        id,
                        container,
                        rows,
                        &items.borrow(),
                        sel,
                        enabled.get(),
                        entry.font_size,
                        entry.bold,
                    );
                }
                Prop::Selected(index) => {
                    // Clamped to the item count — silently, like Items.
                    // Skipping the no-op glyph pass also keeps things quiet
                    // when the core echoes a user pick straight back.
                    let sel = index.min(items.borrow().len().saturating_sub(1));
                    if sel != selected.get() {
                        selected.set(sel);
                        update_radio_glyphs(&rows.borrow(), sel);
                    }
                }
                Prop::Enabled(on) => {
                    enabled.set(on);
                    for row in rows.borrow().iter() {
                        row.setEnabled(on);
                    }
                }
                _ => {}
            },
            NativeWidget::NumberInput { field, stepper, .. } => match prop {
                // None of the stepper's setters fire a control event, so no
                // programmatic application echoes ValueChanged (contract
                // requirement).
                Prop::Value(value) => {
                    // The stepper clamps setValue to its range; mirror the
                    // clamped result into the field.
                    stepper.setValue(value);
                    set_number_text(field, stepper.value());
                }
                Prop::Range { min, max } => {
                    // UIStepper raises NSInvalidArgumentException whenever
                    // min > max, so normalize a degenerate range and order
                    // the two setters so the pair never crosses in between.
                    // The stepper re-clamps its own value to the new range.
                    let (lo, hi) = if max >= min { (min, max) } else { (min, min) };
                    if hi >= stepper.minimumValue() {
                        stepper.setMaximumValue(hi);
                        stepper.setMinimumValue(lo);
                    } else {
                        stepper.setMinimumValue(lo);
                        stepper.setMaximumValue(hi);
                    }
                    set_number_text(field, stepper.value());
                }
                Prop::Step(step) => {
                    // UIStepper requires a strictly positive step.
                    if step > 0.0 {
                        stepper.setStepValue(step);
                    } else {
                        debug_assert!(false, "NumberInput step must be positive, got {step}");
                    }
                }
                // Enabled is applied above, with nothing borrowed.
                _ => {}
            },
            NativeWidget::Divider(_) | NativeWidget::WebView(_) | NativeWidget::Placeholder(_) => {}
        }
    }

    /// (Re)build a `RadioGroup`'s row buttons from its mirrored items,
    /// showing the selected glyph at `selected`. Rebuilding never emits
    /// `SelectionChanged`: the only emitting path is a user tap running the
    /// radioTapped: action.
    #[allow(clippy::too_many_arguments)] // internal plumbing of one widget's state
    fn rebuild_radio_rows(
        self: &Rc<Self>,
        id: WidgetId,
        container: &UIView,
        rows: &RefCell<Vec<Retained<UIButton>>>,
        items: &[String],
        selected: usize,
        enabled: bool,
        font_size: f32,
        bold: bool,
    ) {
        let mtm = self.mtm;
        let proxy = self.proxy();
        let target: &AnyObject = &proxy;
        let mut rows = rows.borrow_mut();
        {
            let mut by_ptr = self.by_ptr.borrow_mut();
            for row in rows.drain(..) {
                by_ptr.remove(&ptr_key(&row));
                row.removeFromSuperview();
            }
        }
        let font = ui_font(font_size, bold);
        for (index, item) in items.iter().enumerate() {
            let button = UIButton::buttonWithType(UIButtonType::System, mtm);
            button.setTitle_forState(Some(&NSString::from_str(item)), UIControlState::Normal);
            if let Some(title_label) = button.titleLabel() {
                // SAFETY: passing Some(valid UIFont), never nil.
                unsafe { title_label.setFont(Some(&font)) };
            }
            button.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Left);
            // Shift the title off the glyph without shrinking it (the
            // matching negative right inset keeps the title's width). The
            // edge-inset properties are deprecated in favor of
            // UIButtonConfiguration but remain fully functional for plain
            // system buttons, which these are — no configuration is set.
            #[allow(deprecated)]
            button.setTitleEdgeInsets(UIEdgeInsets {
                top: 0.0,
                left: RADIO_TITLE_GAP,
                bottom: 0.0,
                right: -RADIO_TITLE_GAP,
            });
            button.setImage_forState(
                radio_glyph(index == selected).as_deref(),
                UIControlState::Normal,
            );
            button.setEnabled(enabled);
            // SAFETY: the proxy implements radioTapped: and is retained by
            // `Shared` for the app's lifetime; UIControl targets are
            // unretained.
            unsafe {
                button.addTarget_action_forControlEvents(
                    Some(target),
                    sel!(radioTapped:),
                    UIControlEvents::TouchUpInside,
                );
            }
            self.by_ptr.borrow_mut().insert(ptr_key(&button), id);
            container.addSubview(&button);
            rows.push(button);
        }
        // Re-place the rows in the current frame: Items can arrive without
        // a following SetFrame when the measured size did not change.
        let bounds = container.bounds();
        Self::layout_radio_rows(&rows, bounds.size.width, bounds.size.height);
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
    fn update_font(&self, id: WidgetId) {
        let widgets = self.widgets.borrow();
        let Some(entry) = widgets.get(&id.0) else {
            return;
        };
        let font = ui_font(entry.font_size, entry.bold);
        match &entry.native {
            // SAFETY (all arms): passing Some(valid UIFont); nil is never
            // passed, which is the only documented hazard for setFont.
            NativeWidget::Label(label) => unsafe { label.setFont(Some(&font)) },
            NativeWidget::Button(button) => {
                if let Some(title_label) = button.titleLabel() {
                    unsafe { title_label.setFont(Some(&font)) };
                }
            }
            NativeWidget::TextInput(field) | NativeWidget::NumberInput { field, .. } => {
                let field = field.clone();
                drop(widgets);
                field.setFont(Some(&font));
            }
            NativeWidget::Checkbox { label, .. } => unsafe { label.setFont(Some(&font)) },
            NativeWidget::TextArea(view) => {
                let view = view.clone();
                drop(widgets);
                view.setFont(Some(&font));
            }
            NativeWidget::RadioGroup { rows, .. } => {
                // The measurer sizes the rows at this font; rows rebuilt
                // later inherit it via rebuild_radio_rows.
                for row in rows.borrow().iter() {
                    if let Some(title_label) = row.titleLabel() {
                        unsafe { title_label.setFont(Some(&font)) };
                    }
                }
            }
            // No text (or, for Select, none the core measures — its frame is
            // a fixed default size and the pop-up title uses the system
            // font), so nothing to keep in sync with the measurer.
            NativeWidget::Slider(_)
            | NativeWidget::Scroll(_)
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar { .. }
            | NativeWidget::Select { .. }
            | NativeWidget::Switch { .. }
            | NativeWidget::Divider(_)
            | NativeWidget::WebView(_)
            | NativeWidget::Placeholder(_) => {}
        }
    }

    /// Map a target-action sender back to its widget id.
    fn widget_for(&self, sender: &UIView) -> Option<WidgetId> {
        self.by_ptr.borrow().get(&ptr_key(sender)).copied()
    }

    /// Scroll the text control being edited back into view, once the
    /// keyboard has made its scroll views shorter. (UIKit does this itself
    /// only for the size a scroll view had when editing began.)
    fn reveal_focused_text(&self) {
        let widgets = self.widgets.borrow();
        let focused = widgets.values().find_map(|entry| {
            let view: &UIView = match &entry.native {
                NativeWidget::TextInput(field) => field,
                NativeWidget::NumberInput { field, .. } => field,
                NativeWidget::TextArea(view) => view,
                _ => return None,
            };
            view.isFirstResponder().then_some(view)
        });
        let Some(focused) = focused else { return };
        let mut ancestor = focused.superview();
        while let Some(view) = ancestor {
            if let Some(scroll) = view.downcast_ref::<UIScrollView>() {
                let rect = focused.convertRect_toView(focused.bounds(), Some(scroll));
                scroll.scrollRectToVisible_animated(rect, false);
            }
            ancestor = view.superview();
        }
    }

    /// The windows on screen, oldest first. Retained copies, so that no
    /// borrow is held while UIKit, which may call back, works on them.
    fn shown_windows(&self) -> Vec<(u32, Retained<UIWindow>)> {
        let windows = self.windows.borrow();
        let mut shown: Vec<_> = windows
            .iter()
            .filter(|(_, entry)| entry.shown.get())
            .map(|(id, entry)| (*id, entry.window.clone()))
            .collect();
        shown.sort_unstable_by_key(|(id, _)| *id);
        shown
    }

    /// Show the windows created since the last call, once their batch is
    /// applied, so that the first paint is fully laid out. Each fills the
    /// one scene, above the older ones, and the newest is key.
    fn show_new_windows(&self) {
        if self.scene.borrow().is_none() {
            return;
        }
        let mut new: Vec<_> = {
            let windows = self.windows.borrow();
            let new = windows
                .iter()
                .filter(|(_, entry)| !entry.shown.replace(true));
            new.map(|(id, entry)| (*id, entry.window.clone())).collect()
        };
        new.sort_unstable_by_key(|(id, _)| *id);
        for (_, window) in new {
            window.makeKeyAndVisible();
        }
        if let Some(id) = self.pending_window.take() {
            let window = self.windows.borrow().get(&id.0).map(|e| e.window.clone());
            if let Some(window) = window {
                window.makeKeyAndVisible();
            }
        }
    }

    /// The scene is gone: let go of it. The windows stay, off screen.
    fn detach_scene(&self) {
        self.cancel_all_page_dialogs();
        self.scene.replace(None);
        for (_, window) in self.shown_windows() {
            window.setWindowScene(None);
        }
    }

    /// A new scene replaces the one that is gone: its windows come back in
    /// the same order, the newest key.
    fn attach_scene(self: &Rc<Self>, scene: &UIWindowScene) {
        self.scene.replace(Some(Retained::from(scene)));
        let windows: Vec<_> = {
            let windows = self.windows.borrow();
            windows.values().map(|entry| entry.window.clone()).collect()
        };
        for window in windows {
            window.setWindowScene(Some(scene));
            // Windows created between scenes start with a zero frame.
            #[allow(deprecated)]
            window.setFrame(scene.coordinateSpace().bounds());
        }
        for (_, window) in self.shown_windows() {
            window.makeKeyAndVisible();
        }
        self.show_new_windows();
        self.pump();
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
        #[unsafe(method(editingBegan:))]
        fn editing_began(&self, sender: &UITextField) {
            self.editing(sender, true);
        }

        #[unsafe(method(editingEnded:))]
        fn editing_ended(&self, sender: &UITextField) {
            self.editing(sender, false);
        }


        #[unsafe(method(preferencesChanged:))]
        fn preferences_changed(&self, _note: &NSNotification) {
            if let Some(state) = self.ivars().state.upgrade() {
                state.report_environment();
            }
        }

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
                    state.edited(id);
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

        // A user tap on a RadioGroup row: move the managed selection to the
        // row, repaint the glyphs, then report the pick.
        #[unsafe(method(radioTapped:))]
        fn radio_tapped(&self, sender: &UIButton) {
            let Some(state) = self.ivars().state.upgrade() else {
                return;
            };
            let Some(id) = state.widget_for(sender) else {
                return;
            };
            let index = {
                let widgets = state.widgets.borrow();
                match widgets.get(&id.0).map(|e| &e.native) {
                    Some(NativeWidget::RadioGroup { rows, selected, .. }) => {
                        let rows = rows.borrow();
                        let index = rows.iter().position(|row| ptr_key(row) == ptr_key(sender));
                        if let Some(index) = index {
                            // Mirror before reporting, so a Selected echo
                            // from the core compares equal and no-ops.
                            selected.set(index);
                            update_radio_glyphs(&rows, index);
                        }
                        index
                    }
                    _ => None,
                }
            };
            if let Some(index) = index {
                state.dispatch(Event::SelectionChanged { id, index });
            }
        }

        // An arrow tap on a NumberInput's stepper. The stepper has already
        // stepped and clamped its value (and it dims the arrow at a bound,
        // so a no-op step never fires); mirror the value into the field and
        // report it.
        #[unsafe(method(stepperChanged:))]
        fn stepper_changed(&self, sender: &UIStepper) {
            let Some(state) = self.ivars().state.upgrade() else {
                return;
            };
            let Some(id) = state.widget_for(sender) else {
                return;
            };
            let value = {
                let widgets = state.widgets.borrow();
                match widgets.get(&id.0).map(|e| &e.native) {
                    Some(NativeWidget::NumberInput { field, stepper, .. }) => {
                        let value = stepper.value();
                        set_number_text(field, value);
                        Some(value)
                    }
                    _ => None,
                }
            };
            if let Some(value) = value {
                state.dispatch(Event::ValueChanged { id, value });
            }
        }

        // Editing ended in a NumberInput's field (focus loss, including via
        // Return): commit the typed text — parse, clamp, emit; or revert
        // the display to the last committed value and emit nothing.
        #[unsafe(method(numberCommitted:))]
        fn number_committed(&self, sender: &UITextField) {
            let Some(state) = self.ivars().state.upgrade() else {
                return;
            };
            let Some(id) = state.widget_for(sender) else {
                return;
            };
            let committed = {
                let widgets = state.widgets.borrow();
                match widgets.get(&id.0).map(|e| &e.native) {
                    Some(NativeWidget::NumberInput { field, stepper, .. }) => {
                        let text = field.text().map(|s| s.to_string()).unwrap_or_default();
                        match parse_number(&text) {
                            Some(typed) => {
                                // setValue clamps to the range; display the
                                // clamped result.
                                stepper.setValue(typed);
                                let value = stepper.value();
                                set_number_text(field, value);
                                Some(value)
                            }
                            None => {
                                set_number_text(field, stepper.value());
                                None
                            }
                        }
                    }
                    _ => None,
                }
            };
            if let Some(value) = committed {
                state.dispatch(Event::ValueChanged { id, value });
            }
        }

        // Return key in a NumberInput's field. The registration alone is
        // the point: hooking EditingDidEndOnExit makes UIKit dismiss the
        // keyboard, which ends editing and commits via numberCommitted:.
        #[unsafe(method(numberReturnPressed:))]
        fn number_return_pressed(&self, _sender: &UITextField) {}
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
        #[unsafe(method(textViewDidBeginEditing:))]
        fn text_view_did_begin_editing(&self, sender: &UITextView) {
            self.editing(sender, true);
        }

        #[unsafe(method(textViewDidEndEditing:))]
        fn text_view_did_end_editing(&self, sender: &UITextView) {
            self.editing(sender, false);
        }


        #[unsafe(method(textViewDidChange:))]
        fn text_view_did_change(&self, sender: &UITextView) {
            if let Some(state) = self.ivars().state.upgrade() {
                if let Some(id) = state.widget_for(sender) {
                    state.edited(id);
                }
            }
        }
    }
);

impl EventProxy {
    fn editing(&self, sender: &UIView, focused: bool) {
        if let Some(state) = self.ivars().state.upgrade() {
            if let Some(id) = state.widget_for(sender) {
                if !focused {
                    state.edited(id);
                }
                // A page's `prompt` only borrows the focus, and so does a
                // dialog of the app's in which nothing can have it.
                if focused || !(state.is_kept(sender) || state.is_set_aside(sender)) {
                    state.focus_changed(id, focused);
                }
            }
        }
    }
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
    /// Where the keyboard is or is going, in screen coordinates.
    keyboard: Cell<CGRect>,
    /// How far it covered the window at the last layout.
    overlap: Cell<CGFloat>,
    /// The scale last reported (1.0 until one is).
    scale: Cell<CGFloat>,
    /// The content size last reported.
    size: Cell<Option<CGSize>>,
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
        #[unsafe(method(traitCollectionDidChange:))]
        fn traits_changed(&self, previous: Option<&objc2_ui_kit::UITraitCollection>) {
            // SAFETY: forward the UIKit callback to UIViewController.
            unsafe { let _: () = msg_send![super(self), traitCollectionDidChange: previous]; }
            if let Some(state) = self.ivars().state.upgrade() {
                state.report_appearance(WindowId(self.ivars().window));
            }
        }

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
            let (insets, keyboard, page) = if state.test_driver {
                (NO_INSETS, 0.0, None)
            } else {
                // A dialog moves for its own keyboard.
                let dialog = state.page_dialog_up(WindowId(window_id));
                let keyboard = match dialog {
                    Some(_) => 0.0,
                    None => self.keyboard_overlap(&view),
                };
                let page = (keyboard > 0.0).then(|| state.focus_in_a_page()).flatten();
                let covered = if page.is_some() { 0.0 } else { keyboard };
                (view.safeAreaInsets(), covered, page)
            };
            let before = self.ivars().overlap.replace(keyboard);
            let keyboard_grew = keyboard > before;
            let bottom = insets.bottom.max(keyboard);
            let content_frame = CGRect::new(
                CGPoint::new(insets.left, insets.top),
                CGSize::new(
                    (bounds.size.width - insets.left - insets.right).max(0.0),
                    (bounds.size.height - insets.top - bottom).max(0.0),
                ),
            );
            {
                let windows = state.windows.borrow();
                // Closed, and on its way out.
                let Some(entry) = windows.get(&window_id) else {
                    return;
                };
                entry.content.setFrame(content_frame);
            }
            // SAFETY: a plain getter.
            let scale = unsafe { view.traitCollection().displayScale() };
            if scale > 0.0 && self.ivars().scale.replace(scale) != scale {
                state.dispatch(Event::WindowScaleChanged {
                    window: WindowId(window_id),
                    scale: scale as f32,
                });
            }
            if self.ivars().size.replace(Some(content_frame.size)) != Some(content_frame.size) {
                state.dispatch(Event::WindowResized {
                    window: WindowId(window_id),
                    width: content_frame.size.width as f32,
                    height: content_frame.size.height as f32,
                });
            }
            if keyboard_grew {
                state.reveal_focused_text();
            }
            if let Some(page) = page.filter(|_| before > 0.0) {
                web_view::reveal_focus(page);
            }
        }

        #[unsafe(method(keyboardWillChangeFrame:))]
        fn keyboard_will_change_frame(&self, note: &NSNotification) {
            // SAFETY: a valid constant exported by UIKit.
            let key: &AnyObject = unsafe { UIKeyboardFrameEndUserInfoKey };
            let frame = note
                .userInfo()
                .and_then(|info| info.objectForKey(key))
                .and_then(|value| value.downcast::<NSValue>().ok());
            let Some(frame) = frame else { return };
            // SAFETY: UIKit documents this value as a CGRect.
            self.ivars().keyboard.set(unsafe { frame.CGRectValue() });
            if let Some(view) = self.view() {
                view.setNeedsLayout();
            }
            if let Some(state) = self.ivars().state.upgrade() {
                state.move_page_dialog(WindowId(self.ivars().window));
            }
        }

        // Laid out once the focus has arrived: a field's end of editing comes
        // first.
        #[unsafe(method(focusMoved:))]
        fn focus_moved(&self, _note: &NSNotification) {
            if let Some(view) = self.view() {
                view.setNeedsLayout();
            }
        }
    }
);

impl RootViewController {
    /// How far a docked keyboard covers `view` from the bottom (see
    /// [`rules::keyboard_overlap`]).
    fn keyboard_overlap(&self, view: &UIView) -> CGFloat {
        let Some(window) = view.window() else {
            return 0.0;
        };
        let Some(scene) = window.windowScene() else {
            return 0.0;
        };
        let rect = |r: CGRect| ScreenRect {
            x: r.origin.x,
            y: r.origin.y,
            width: r.size.width,
            height: r.size.height,
        };
        let in_window = view.convertRect_toView(view.bounds(), Some(&window));
        rules::keyboard_overlap(
            rect(self.ivars().keyboard.get()),
            rect(scene.screen().bounds()),
            // To no window: to screen coordinates.
            rect(window.convertRect_toWindow(in_window, None)),
        )
    }

    fn new(mtm: MainThreadMarker, ivars: RootControllerIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: UIViewController's plain `init` is a valid designated
        // initializer for a programmatically created controller (no nib).
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; AppDelegate does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumAppDelegate"]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl UIApplicationDelegate for AppDelegate {
        // Names the scene delegate here, so the app's Info.plist need not.
        #[unsafe(method_id(application:configurationForConnectingSceneSession:options:))]
        fn configuration_for_scene(
            &self,
            _application: &UIApplication,
            session: &UISceneSession,
            _options: &UISceneConnectionOptions,
        ) -> Retained<UISceneConfiguration> {
            let configuration = UISceneConfiguration::initWithName_sessionRole(
                UISceneConfiguration::alloc(self.mtm()),
                None,
                &session.role(),
            );
            // An external display's scene gets no delegate, so no content:
            // the display then mirrors the iPad.
            if is_application(session) {
                // SAFETY: SceneDelegate conforms to UIWindowSceneDelegate.
                unsafe { configuration.setDelegateClass(Some(SceneDelegate::class())) };
            }
            configuration
        }
    }
);

define_class!(
    // SAFETY: NSObject has no subclassing requirements; SceneDelegate does
    // not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumSceneDelegate"]
    struct SceneDelegate;

    unsafe impl NSObjectProtocol for SceneDelegate {}

    unsafe impl UIWindowSceneDelegate for SceneDelegate {}

    unsafe impl UISceneDelegate for SceneDelegate {
        #[unsafe(method(scene:willConnectToSession:options:))]
        fn scene_will_connect(
            &self,
            scene: &UIScene,
            session: &UISceneSession,
            _options: &UISceneConnectionOptions,
        ) {
            let Some(scene) = scene.downcast_ref::<UIWindowScene>() else {
                return;
            };
            let running = RUNNING.get();
            let connected = running.map(|state| state.scene.borrow().is_some());
            match (
                rules::scene_use(is_application(session), connected),
                running,
            ) {
                (SceneUse::Start, _) => {}
                (SceneUse::Reattach, Some(state)) => return state.attach_scene(scene),
                (SceneUse::Reattach, None) | (SceneUse::Ignore, _) => return,
            }
            let pending = PENDING
                .take()
                .expect("something to start is stored before UIApplicationMain");
            match pending {
                Pending::App(core) => {
                    Shared::start(core, Retained::from(scene), false, self.mtm());
                }
                Pending::Tests(tests) => driver::schedule(tests, scene),
            }
        }

        #[unsafe(method(sceneDidDisconnect:))]
        fn scene_did_disconnect(&self, scene: &UIScene) {
            let Some(state) = RUNNING.get() else { return };
            let scene: *const UIScene = scene;
            let ours = state.scene.borrow().as_ref().is_some_and(|ours| {
                let ours: &UIScene = ours;
                std::ptr::eq(ours, scene)
            });
            if ours {
                state.detach_scene();
            }
        }
    }
);

/// Whether `session` is an ordinary application one, which takes touches.
fn is_application(session: &UISceneSession) -> bool {
    // SAFETY: a valid constant exported by UIKit.
    *session.role() == *unsafe { UIWindowSceneSessionRoleApplication }
}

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
        core.set_metrics(crate::ios_metrics::IosMetrics);
        core.set_capabilities(capabilities());
        run_application(Pending::App(core), mtm)
    }
}

/// Enter `UIApplicationMain`, which never returns, and start `pending` in the
/// first scene.
fn run_application(pending: Pending, mtm: MainThreadMarker) -> ! {
    PENDING.set(Some(pending));
    let delegate_class = NSString::from_class(AppDelegate::class());
    UIApplication::main(None, Some(&delegate_class), mtm)
}

/// What this backend supports, and nothing else: the core then lowers or
/// leaves out the rest.
fn capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.window_focus = true;
    caps.focus = true;
    caps.key_events = true;
    caps.key_equivalents = true;
    caps.button_roles = true;
    caps.ime_composition = true;
    caps.modal_surfaces = true;
    caps.surface_button_roles = true;
    caps.surface_key_equivalents = true;
    caps.timers = true;
    caps.environment = true;
    caps.window_appearance_reports = true;
    caps.window_appearance_override = true;
    caps.window_background_updates = true;
    caps.hidden = true;
    caps.sibling_order = true;
    caps.window_scale = true;
    caps.symbol_images = true;
    caps.web_view = true;
    caps.web_view_failures = true;
    caps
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
/// Keep the `UIApplicationSceneManifest` key in the app's `Info.plist`, with
/// `UIApplicationSupportsMultipleScenes` false and no scene configurations
/// (the backend names its own scene delegate). iOS 27 starts an app without
/// the key too; iOS 17 to 26 have not been tried.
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

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER: `ColorValue::System` goes through the core's static
/// light-appearance table. A real mapping would use the dynamic `UIColor`s
/// (`labelColor`, `tintColor`, ...).
fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("uikit", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}
