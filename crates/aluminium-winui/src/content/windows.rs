//! A window's content: one island in the shell's window, and in it a canvas,
//! on which the core places the widgets.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{Modifiers, WidgetId, WindowId};
use aluminium_windows::line::{Place, Shell};
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, IsWindowEnabled, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindow, IsChild, SetWindowPos, GW_OWNER, HWND_TOP,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};
use windows_core::{EventRevoker, Interface};

use super::{asks, hover, menu_keys, pointer, ring, tables, WinUiContent};
use crate::bindings::{
    Canvas, ContextRequestedEventArgs, DependencyObject,
    DesktopWindowXamlSourceTakeFocusRequestedEventArgs, DoubleTappedRoutedEventArgs, ElementTheme,
    FindNextElementOptions, FocusManager, FocusNavigationDirection, FocusState,
    IContextRequestedEventArgs, IDoubleTappedRoutedEventArgs, IFrameworkElement, IPanel,
    IPointerPoint, IPointerRoutedEventArgs, IRightTappedRoutedEventArgs, ITappedRoutedEventArgs,
    IUIElement, IXamlRoot4, InputPointerSource, KeyRoutedEventArgs, Panel, Point,
    PointerDeviceType, PointerEventArgs, PointerRoutedEventArgs, RightTappedRoutedEventArgs,
    TappedRoutedEventArgs, UIElement, UIElementCollection, VisualTreeHelper, XamlReader,
    XamlSourceFocusNavigationReason,
};
use crate::handler;
use crate::xaml::host::{navigate, Island};
use crate::xaml::{usable, Result};

pub(super) struct Window {
    // In the order they end.
    _take_focus: EventRevoker,
    _pointer: [EventRevoker; 7],
    _key: EventRevoker,
    /// Of the pointer, whoever takes it.
    _any: [EventRevoker; 3],
    pub(super) id: WindowId,
    root: Panel,
    /// The widgets are on this one, which has all of the root.
    list: Canvas,
    island: Island,
    pub(super) hwnd: HWND,
    pub(super) placed: Cell<Option<Place>>,
    /// The topmost dialog that the core draws in it: the focus stays in there.
    pub(super) scope: RefCell<Option<UIElement>>,
    /// The focus is being brought into the island.
    entering: Cell<bool>,
    /// The window of XAML's and the widget that had the keyboard in here when
    /// this one was left.
    pub(super) left: Cell<Option<(HWND, Option<WidgetId>)>>,
}

/// Where the keyboard is, in a window that has it.
pub(super) enum Inside {
    Widget(WidgetId),
    /// In what this widget has open: a drop-down's list. The widget has the
    /// focus as far as the core can tell.
    Open(WidgetId),
    /// In something of XAML's that is no widget and none's.
    Else,
    /// On the window itself, or in its bars.
    Nothing,
}

impl Window {
    pub(super) fn open(id: WindowId, hwnd: HWND, content: &Weak<WinUiContent>) -> Result<Self> {
        let island = Island::new(hwnd)?;
        // From text, as no code can name a theme's brush.
        let root: Panel = XamlReader::Load(
            r#"<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource SolidBackgroundFillColorBaseBrush}"/>"#,
        )?
        .cast()?;
        let list = Canvas::new()?;
        let inside = usable::root(&list.cast()?)?;
        root.cast::<IPanel>()?.Children()?.Append(&inside)?;
        island.set_content(&root.cast()?)?;
        // What no control has taken: the widget's it is meant for. The rest
        // would go on to the scroll view that XAML puts round it all, which
        // takes the focus then.
        let ui = root.cast::<IUIElement>()?;
        let of = content.clone();
        let pressed = ui.PointerPressed(handler!(move |args: PointerRoutedEventArgs| {
            let _ = args.SetHandled(true);
            let Some(of) = of.upgrade() else { return };
            // The move there may be in it.
            hover::passed(&of, id, args);
            // An event XAML cannot say anything about any more is no event.
            let _ = pointer::pressed(&of, id, args);
        }))?;
        let of = content.clone();
        let moved = ui.PointerMoved(handler!(move |args: PointerRoutedEventArgs| {
            let Some(of) = of.upgrade() else { return };
            hover::passed(&of, id, args);
            if let Some(widget) = pointer::target(&of, id, args) {
                let _ = widget.control.pointer().map(|p| p.hovered_at(args));
            }
        }))?;
        let of = content.clone();
        let exited = ui.PointerExited(handler!(move || {
            if let Some(of) = of.upgrade() {
                hover::gone(&of, id);
            }
        }))?;
        // Every press, whatever control has it: XAML's controls keep theirs.
        let island_of = ui.XamlRoot()?.cast::<IXamlRoot4>()?.ContentIsland()?;
        let source = InputPointerSource::GetForIsland(&island_of)?;
        let of = content.clone();
        let any_press = source.PointerPressed(handler!(move |args: PointerEventArgs| {
            if let Some(of) = of.upgrade() {
                of.menu_keys.pressed();
                if let Some(window) = of.window(id) {
                    ring::pressed(&of, &window);
                }
                of.shell.pressed(id);
                let at = args.CurrentPoint().and_then(|point| point.Position());
                if let Ok(at) = at {
                    tables::pressed(&of, id, (at.x, at.y));
                }
            }
        }))?;
        let of = content.clone();
        let any_release = source.PointerReleased(handler!(move || {
            if let Some(of) = of.upgrade() {
                tables::released(&of);
            }
        }))?;
        let of = content.clone();
        let any_loss = source.PointerCaptureLost(handler!(move || {
            if let Some(of) = of.upgrade() {
                tables::released(&of);
            }
        }))?;
        let of = content.clone();
        let asked = ui.ContextRequested(handler!(move |args: ContextRequestedEventArgs| {
            if let Some(of) = of.upgrade() {
                let _ = asks::asked(&of, id, args);
            }
        }))?;
        let of = content.clone();
        let tapped = ui.RightTapped(handler!(move |args: RightTappedRoutedEventArgs| {
            if let Some(of) = of.upgrade() {
                let _ = asks::tapped(&of, id, args);
            }
        }))?;
        let of = content.clone();
        let tap = ui.Tapped(handler!(move |args: TappedRoutedEventArgs| {
            let args = args.cast::<ITappedRoutedEventArgs>();
            if let (Some(of), Ok(args)) = (of.upgrade(), args) {
                let _ = touched(
                    args.PointerDeviceType(),
                    || tap_at(&of, id, 1, |on| args.GetPosition(on)),
                    || args.SetHandled(true),
                );
            }
        }))?;
        let of = content.clone();
        let taps = ui.DoubleTapped(handler!(move |args: DoubleTappedRoutedEventArgs| {
            let args = args.cast::<IDoubleTappedRoutedEventArgs>();
            if let (Some(of), Ok(args)) = (of.upgrade(), args) {
                let _ = touched(
                    args.PointerDeviceType(),
                    || tap_at(&of, id, 2, |on| args.GetPosition(on)),
                    || args.SetHandled(true),
                );
            }
        }))?;
        let of = content.clone();
        let key = ui.KeyDown(handler!(move |args: KeyRoutedEventArgs| {
            let (Some(of), Ok(key)) = (of.upgrade(), args.Key()) else {
                return;
            };
            let unused = of.menu_keys.unused(key.0);
            if let (Some((key, with)), Some(window)) = (unused, of.window(id)) {
                menu_keys::command(window.hwnd, key, with);
            }
        }))?;
        // Tab left the last control, or the first one backwards: on at the
        // other end, as in a window of Windows' own.
        let content = content.clone();
        let take_focus = island.source().TakeFocusRequested(handler!(
            move |args: DesktopWindowXamlSourceTakeFocusRequestedEventArgs| {
                let reason = args.Request().and_then(|request| request.Reason());
                let window = content.upgrade().and_then(|content| content.window(id));
                if let (Some(window), Ok(reason)) = (window, reason) {
                    window.enter(reason == XamlSourceFocusNavigationReason::Last);
                }
            }
        ))?;
        Ok(Window {
            _take_focus: take_focus,
            _pointer: [pressed, moved, exited, asked, tapped, tap, taps],
            _key: key,
            _any: [any_press, any_release, any_loss],
            id,
            root,
            list,
            island,
            hwnd,
            placed: Cell::new(None),
            scope: RefCell::default(),
            entering: Cell::new(false),
            left: Cell::new(None),
        })
    }

    pub(super) fn place(&self, place: Place) -> Result<()> {
        self.placed.set(Some(place));
        self.island.place(place.rect)
    }

    /// XAML has the colours of high contrast by itself, in either theme.
    pub(super) fn set_dark(&self, dark: bool) -> Result<()> {
        let theme = match dark {
            true => ElementTheme::Dark,
            false => ElementTheme::Light,
        };
        self.root
            .cast::<IFrameworkElement>()?
            .SetRequestedTheme(theme)
    }

    /// The panel the widgets are on, whose units are the core's.
    pub(super) fn list(&self) -> Result<UIElement> {
        self.list.cast()
    }

    pub(super) fn children(&self) -> Result<UIElementCollection> {
        self.list.cast::<IPanel>()?.Children()
    }

    /// The focus to the first or the last control. Whether one took it.
    ///
    /// When none can, XAML asks us from inside this call to take the focus
    /// back (`TakeFocusRequested`), as after a Tab past the last one. It is
    /// not entered again then, and the focus is on nothing.
    pub(super) fn enter(&self, last: bool) -> bool {
        if self.entering.replace(true) {
            return false;
        }
        if let Some(scope) = self.scope.borrow().clone() {
            self.entering.set(false);
            return enter_in(&scope, last).unwrap_or(false);
        }
        let reason = match last {
            true => XamlSourceFocusNavigationReason::Last,
            false => XamlSourceFocusNavigationReason::First,
        };
        let moved = navigate(self.island.source(), reason).unwrap_or(false);
        self.entering.set(false);
        moved
    }

    /// What Tab comes to first in it, or in its dialog.
    pub(super) fn first(&self) -> Option<UIElement> {
        let scope = self.scope.borrow().clone();
        let scope = match scope {
            Some(scope) => scope,
            None => self.root.cast().ok()?,
        };
        let object = scope.cast::<DependencyObject>().ok()?;
        let found = FocusManager::FindFirstFocusableElement(&object).ok()?;
        found.cast().ok()
    }

    /// What the keyboard gets to: its dialog, or all of it.
    fn reach(&self) -> Result<DependencyObject> {
        match self.scope.borrow().clone() {
            Some(scope) => scope.cast(),
            None => self.root.cast(),
        }
    }

    /// Whether something in it, or in its dialog, can have the focus that is not
    /// `element` or in it.
    pub(super) fn has_more_than(&self, element: &UIElement) -> bool {
        let Ok(scope) = self.reach() else {
            return false;
        };
        let ends = [
            FocusManager::FindFirstFocusableElement(&scope),
            FocusManager::FindLastFocusableElement(&scope),
        ];
        let inside = |end: DependencyObject| {
            let up = |at: &DependencyObject| VisualTreeHelper::GetParent(at).ok();
            let mut way = std::iter::successors(Some(end), up);
            way.any(|at| at.cast::<UIElement>().is_ok_and(|at| at == *element))
        };
        ends.into_iter().flatten().any(|end| !inside(end))
    }

    /// The focus on to the next control, or `back` to the one before, as Tab
    /// moves it. Whether the key was of use. It is not if XAML refuses the step:
    /// then the focus stays.
    pub(super) fn step(&self, back: bool) -> bool {
        let from = self.focused();
        match self.try_step(back) {
            Ok(()) => true,
            Err(why) => {
                eprintln!("aluminium-winui: Tab did not move the focus: {why}");
                self.focused().ok() != from.ok()
            }
        }
    }

    fn try_step(&self, back: bool) -> Result<()> {
        let options = FindNextElementOptions::new()?;
        // Of the window, also in a dialog, which keeps the focus by itself
        // (`Prop::Modal`).
        options.SetSearchRoot(&self.root.cast::<DependencyObject>()?)?;
        let to = match back {
            true => FocusNavigationDirection::Previous,
            false => FocusNavigationDirection::Next,
        };
        if !FocusManager::TryMoveFocusWithOptions(to, &options)? {
            self.enter(back);
            return Ok(());
        }
        // XAML has not seen the key, and shows no ring by itself.
        let now = self.focused()?.cast::<IUIElement>()?;
        now.Focus(FocusState::Keyboard)?;
        Ok(())
    }

    /// What XAML keeps the focus on, also while another window has the keyboard.
    fn focused(&self) -> Result<DependencyObject> {
        let root = self.root.cast::<IUIElement>()?.XamlRoot()?;
        FocusManager::GetFocusedElementWithRoot(&root)?.cast()
    }

    /// Where the pointer of `args` is, in the units of the core.
    pub(super) fn at(&self, args: &PointerRoutedEventArgs) -> Result<(f32, f32)> {
        let point = args
            .cast::<IPointerRoutedEventArgs>()?
            .GetCurrentPoint(&self.list.cast::<UIElement>()?)?;
        let at = point.cast::<IPointerPoint>()?.Position()?;
        Ok((at.x, at.y))
    }

    /// Whether the pointer of `args` is the mouse's.
    pub(super) fn is_mouse(&self, args: &PointerRoutedEventArgs) -> Result<bool> {
        let args = args.cast::<IPointerRoutedEventArgs>()?;
        let point = args.GetCurrentPoint(&self.list.cast::<UIElement>()?)?;
        Ok(point.cast::<IPointerPoint>()?.PointerDeviceType()? == PointerDeviceType::Mouse)
    }

    /// Where the pointer asks for a menu with `args`, in the same units. `None`:
    /// the keyboard does.
    pub(super) fn asked_at(&self, args: &IContextRequestedEventArgs) -> Result<Option<(f32, f32)>> {
        let mut at = Point::default();
        let by_pointer = args.TryGetPosition(&self.list.cast::<UIElement>()?, &mut at)?;
        Ok(by_pointer.then_some((at.x, at.y)))
    }

    /// Where the right button or a long press ended, in the same units.
    pub(super) fn tapped_at(&self, args: &IRightTappedRoutedEventArgs) -> Result<(f32, f32)> {
        let at = args.GetPosition(&self.list.cast::<UIElement>()?)?;
        Ok((at.x, at.y))
    }

    /// Whether `hwnd` is in this window, and not the window itself: a number
    /// from earlier may be another window's by now, or nobody's.
    pub(super) fn has(&self, hwnd: HWND) -> bool {
        // SAFETY: a plain query.
        unsafe { IsChild(self.hwnd, hwnd) }.as_bool()
    }

    /// XAML's window for input comes before those of pages, which are beside it: then
    /// a program that reads the window has all of it in one walk.
    pub(super) fn input_first(&self) {
        // SAFETY: windows of the island, by their names.
        unsafe {
            let mut bridge = None;
            while let Ok(next) = FindWindowExW(Some(self.hwnd), bridge, None, None) {
                let input = FindWindowExW(Some(next), None, w!("InputSiteWindowClass"), None);
                if let Ok(input) = input {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(input, Some(HWND_TOP), 0, 0, 0, 0, flags);
                }
                bridge = Some(next);
            }
        }
    }

    /// Whether the text of a document that names `hwnd` is this window's: it
    /// may name the window itself.
    pub(super) fn has_text_of(&self, shell: &Shell, hwnd: HWND) -> bool {
        is_or_has(self.hwnd, hwnd) && shell.strip_window(hwnd).is_none()
    }

    /// What the pointer holds ends: XAML goes on with a drag, or a press,
    /// behind a dialog. The element with the pointer may be a part of a control.
    pub(super) fn let_go(&self) {
        fn each(of: &DependencyObject) -> Result<()> {
            if let Ok(element) = of.cast::<IUIElement>() {
                element.ReleasePointerCaptures()?;
            }
            for n in 0..VisualTreeHelper::GetChildrenCount(of)? {
                each(&VisualTreeHelper::GetChild(of, n)?)?;
            }
            Ok(())
        }
        // What is in the middle of a change of its own has nothing to let go.
        let _ = self.root.cast().and_then(|root| each(&root));
    }

    /// Whether the user can do anything in it: a dialog that blocks it
    /// disables it. Windows keeps only the pointer and the keyboard from it
    /// then, not what assistive technology asks for.
    pub(super) fn is_usable(&self) -> bool {
        // SAFETY: a plain query.
        unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
    }

    /// Whether the island has the keyboard: Windows is asked, as XAML keeps a
    /// focused element for each content, also when its window has not got it.
    pub(super) fn has_keyboard(&self, shell: &Shell) -> bool {
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        self.has(focus) && shell.strip_window(focus).is_none()
    }

    /// Where the keyboard is; `widget` knows the widget of an element.
    pub(super) fn focus(
        &self,
        shell: &Shell,
        widget: impl Fn(usize) -> Option<WidgetId>,
    ) -> Inside {
        if !self.has_keyboard(shell) {
            return Inside::Nothing;
        }
        let Ok(mut element) = self.focused() else {
            return Inside::Nothing;
        };
        // The control itself, or the one it is a part of.
        loop {
            if let Some(id) = element
                .cast::<UIElement>()
                .ok()
                .and_then(|ui| widget(ui.as_raw() as usize))
            {
                return Inside::Widget(id);
            }
            match VisualTreeHelper::GetParent(&element) {
                Ok(parent) => element = parent,
                Err(_) => break,
            }
        }
        // The root has it after the control with the focus went.
        let ours = element.cast::<UIElement>().ok() == self.root.cast::<UIElement>().ok();
        match ours {
            true => Inside::Nothing,
            false => Inside::Else,
        }
    }
}

/// What comes of a tap if it was a finger's, which is its end then.
fn touched(
    by: Result<PointerDeviceType>,
    tap: impl FnOnce() -> Result<bool>,
    end: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if by? == PointerDeviceType::Touch && tap()? {
        end()?;
    }
    Ok(())
}

/// A tap in window `id`, the `count`th, at the place that it has on an element.
fn tap_at(
    content: &WinUiContent,
    id: WindowId,
    count: u32,
    place: impl FnOnce(&UIElement) -> Result<Point>,
) -> Result<bool> {
    let Some(window) = content.window(id) else {
        return Ok(false);
    };
    let at = place(&window.list()?)?;
    tables::tapped(content, id, (at.x, at.y), count)
}

/// The focus to the first or the last control in `scope`, or to itself. Whether
/// one took it.
fn enter_in(scope: &UIElement, last: bool) -> Result<bool> {
    let object = scope.cast::<DependencyObject>()?;
    let found = match last {
        true => FocusManager::FindLastFocusableElement(&object),
        false => FocusManager::FindFirstFocusableElement(&object),
    };
    let to = found.and_then(|found| found.cast::<IUIElement>());
    to.or_else(|_| scope.cast::<IUIElement>())?
        .Focus(FocusState::Keyboard)
}

/// Whether `hwnd` is `window` or in it.
pub(crate) fn is_or_has(window: HWND, hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    hwnd == window || unsafe { IsChild(window, hwnd) }.as_bool()
}

pub(super) fn is_shift_down() -> bool {
    // SAFETY: a plain query.
    unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 }
}

/// What of the keyboard counts for Tab, now.
pub(super) fn tab_modifiers() -> Modifiers {
    // SAFETY: a plain query.
    let control = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
    let held = [
        (control, Modifiers::CONTROL),
        (is_shift_down(), Modifiers::SHIFT),
    ];
    let held = held.into_iter().filter(|(down, _)| *down);
    held.fold(Modifiers::NONE, |all, (_, one)| all | one)
}

/// The window that `hwnd` belongs to, if it is a popup of XAML's.
pub(super) fn owner_of_popup(hwnd: HWND) -> Option<HWND> {
    let mut name = [0; 64];
    // SAFETY: plain queries; the buffer is ours.
    let (length, owner) = unsafe {
        (
            GetClassNameW(hwnd, &mut name) as usize,
            GetWindow(hwnd, GW_OWNER),
        )
    };
    let xaml = String::from_utf16_lossy(&name[..length]).starts_with("Microsoft.UI.");
    owner.ok().filter(|_| xaml)
}
