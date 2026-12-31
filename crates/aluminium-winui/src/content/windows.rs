//! A window's content: one island in the shell's window, and in it a canvas,
//! on which the core places the widgets.

use std::cell::Cell;
use std::rc::Weak;

use aluminium_core::protocol::{WidgetId, WindowId};
use aluminium_windows::line::{Place, Shell};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, IsWindowEnabled, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindow, IsChild, GW_OWNER};
use windows_core::{EventRevoker, Interface};

use super::WinUiContent;
use crate::bindings::{
    Canvas, DependencyObject, DesktopWindowXamlSourceTakeFocusRequestedEventArgs, ElementTheme,
    FocusManager, IFrameworkElement, IPanel, IUIElement, Panel, PointerRoutedEventArgs, UIElement,
    UIElementCollection, VisualTreeHelper, XamlReader, XamlSourceFocusNavigationReason,
};
use crate::handler;
use crate::xaml::host::{navigate, Island};
use crate::xaml::{usable, Result};

pub(super) struct Window {
    // In the order they end.
    _take_focus: EventRevoker,
    _pressed: EventRevoker,
    pub(super) id: WindowId,
    root: Panel,
    /// The widgets are on this one, which has all of the root.
    list: Canvas,
    island: Island,
    pub(super) hwnd: HWND,
    pub(super) placed: Cell<Option<Place>>,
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
        // What nothing has a use for would go on to the scroll view that XAML
        // puts round it all, which takes the focus then.
        let pressed = root.cast::<IUIElement>()?.PointerPressed(handler!(
            move |args: PointerRoutedEventArgs| {
                let _ = args.SetHandled(true);
            }
        ))?;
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
            _pressed: pressed,
            id,
            root,
            list,
            island,
            hwnd,
            placed: Cell::new(None),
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
        let reason = match last {
            true => XamlSourceFocusNavigationReason::Last,
            false => XamlSourceFocusNavigationReason::First,
        };
        let moved = navigate(self.island.source(), reason).unwrap_or(false);
        self.entering.set(false);
        moved
    }

    /// Whether `hwnd` is in this window: a number from earlier may be another
    /// window's by now, or nobody's.
    pub(super) fn has(&self, hwnd: HWND) -> bool {
        // SAFETY: a plain query.
        unsafe { IsChild(self.hwnd, hwnd) }.as_bool()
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
        let element = || -> Result<DependencyObject> {
            let root = self.root.cast::<IUIElement>()?.XamlRoot()?;
            FocusManager::GetFocusedElementWithRoot(&root)?.cast()
        };
        let Ok(mut element) = element() else {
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

pub(super) fn is_shift_down() -> bool {
    // SAFETY: a plain query.
    unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 }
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
