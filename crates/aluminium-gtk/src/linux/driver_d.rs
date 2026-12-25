//! [`GtkTestDriver`]'s WS-1D unified hooks (`BackendTestDriver` in
//! `aluminium_core::inspect`) and the WS-6D chrome hooks.
//!
//! Window-coordinate pointer input goes through the X server (XTEST), as in
//! [`driver_c`](super::driver_c): `(x, y)` is a point in the window's
//! content area (its root canvas), which the real pointer is moved to.
//! Modifiers are held with real key presses around the button.

use super::chrome::ItemWidget;
use super::driver::{deliver, move_pointer_to_point, real_pointer};
use super::native::Native;
use super::{xtest, GtkTestDriver};
use aluminium_core::inspect::{BackendTestDriver, DriverResult, PointerPress, WindowCapture};
use aluminium_core::protocol::Rect;
use aluminium_core::protocol::{
    Environment, Icon, Modifiers, NativeToolbarItem, PointerButton, ToolbarItemId, WidgetId,
    WindowId, WindowStyle,
};
use gtk4::prelude::*;

/// A split view's shown pane frames (`None`: collapsed) and divider hit
/// areas (`None`: not shown), from [`GtkTestDriver::split_frames`].
pub type SplitFrames = (Vec<Option<Rect>>, Vec<Option<Rect>>);

/// X keysyms of the modifier keys, in the order they are pressed.
const MODIFIER_KEYS: [(Modifiers, u32); 4] = [
    (Modifiers::SHIFT, 0xffe1),
    (Modifiers::CONTROL, 0xffe3),
    (Modifiers::ALT, 0xffe9),
    (Modifiers::META, 0xffeb),
];

/// Press `modifiers` with real keys; returns the keycodes to release.
fn hold(pointer: &xtest::Pointer, modifiers: Modifiers) -> DriverResult<Vec<u8>> {
    let mut held = Vec::new();
    for (flag, keysym) in MODIFIER_KEYS {
        if modifiers.contains(flag) {
            let code = pointer
                .keycode(keysym)
                .ok_or_else(|| format!("no keycode for {flag:?}"))?;
            pointer.key(code, true);
            held.push(code);
        }
    }
    Ok(held)
}

fn release(pointer: &xtest::Pointer, held: Vec<u8>) {
    for code in held.into_iter().rev() {
        pointer.key(code, false);
    }
}

/// The X button number of a protocol button.
fn x_button(button: PointerButton) -> DriverResult<u8> {
    Ok(match button {
        PointerButton::Primary => 1,
        PointerButton::Middle => 2,
        PointerButton::Secondary => 3,
        other => return Err(format!("cannot synthesize {other:?} presses")),
    })
}

impl GtkTestDriver {
    /// `window`'s root canvas and the XTEST pointer of its display.
    pub(super) fn content_pointer(
        &self,
        window: WindowId,
    ) -> DriverResult<(gtk4::Widget, xtest::Pointer)> {
        let root = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .map(|entry| entry.root.clone().upcast::<gtk4::Widget>())
            .ok_or_else(|| format!("no window {}", window.0))?;
        let pointer = real_pointer(&root)
            .ok_or("the display takes no injected input (needs X11 with XTEST)")?;
        Ok((root, pointer))
    }

    /// Press or release `press` at `(x, y)` in `window`, with its modifiers
    /// held.
    pub(super) fn button_in_window(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
        down: bool,
    ) -> DriverResult {
        let button = x_button(press.button)?;
        let (root, pointer) = self.content_pointer(window)?;
        move_pointer_to_point(&pointer, &root, (x, y));
        let held = hold(&pointer, press.modifiers)?;
        pointer.button(button, down);
        release(&pointer, held);
        deliver(&root.display());
        Ok(())
    }

    /// Move to `(x, y)` in `window` with `modifiers` held.
    pub(super) fn move_with(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        let (root, pointer) = self.content_pointer(window)?;
        let held = hold(&pointer, modifiers)?;
        move_pointer_to_point(&pointer, &root, (x, y));
        release(&pointer, held);
        deliver(&root.display());
        Ok(())
    }

    /// Take the pointer away from `window` as the system does when it
    /// takes over a gesture: every capture in the window ends with
    /// `Cancel`, through the same path as GDK's grab-broken event
    /// ([`pointer::watch_grab`](super::pointer::watch_grab)).
    ///
    /// Simulated, not real input: on X11 only a grab by this same client
    /// can break the implicit grab of a press, and neither XTEST nor
    /// GTK 4's public API can start one (a GTK popover's grab was tried:
    /// GDK 4.14 under Xvfb sends no grab-broken event for it).
    pub(super) fn take_pointer(&mut self, window: WindowId) -> DriverResult {
        let gtk_window = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .map(|entry| entry.window.clone())
            .ok_or_else(|| format!("no window {}", window.0))?;
        super::pointer::cancel_captures_in(&self.shared, gtk_window.upcast_ref());
        Ok(())
    }

    /// A secondary click at `(x, y)` in widget `id`'s frame.
    pub(super) fn secondary_click_at(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        let root = self.native_widget(id).ok_or("unknown widget")?;
        let pointer = real_pointer(&root)
            .ok_or("the display takes no injected input (needs X11 with XTEST)")?;
        move_pointer_to_point(&pointer, &root, (x, y));
        pointer.button(3, true);
        pointer.button(3, false);
        deliver(&root.display());
        Ok(())
    }

    /// Hold `environment` as the platform's (`None`: the real one again),
    /// and report it.
    pub(super) fn hold_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        self.shared
            .system_appearance
            .simulate_environment(environment);
        super::sync_environment(&self.shared);
        Ok(())
    }

    /// The window's content in device pixels, as the trait's capture wants
    /// it (see [`capture`](Self::capture)).
    pub(super) fn window_capture(&self, window: WindowId) -> Option<WindowCapture> {
        let capture = self.capture(window)?;
        Some(WindowCapture::new(
            capture.width as u32,
            capture.height as u32,
            capture.pixels,
        ))
    }

    // ---- chrome -----------------------------------------------------------

    /// The split view `id`, its window, and its origin in that window's
    /// content.
    fn split_in_window(&self, id: WidgetId) -> DriverResult<(WindowId, (f32, f32))> {
        let state = self.shared.state.borrow();
        let entry = state
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        let Native::Split(split) = &entry.native else {
            return Err(format!("{id} is not a split view"));
        };
        let canvas: gtk4::Widget = split.canvas.clone().upcast();
        for (window, w) in &state.windows {
            if let Some(p) = canvas.compute_point(&w.root, &gtk4::graphene::Point::zero()) {
                return Ok((*window, (p.x(), p.y())));
            }
        }
        Err(format!("{id} is not in a window"))
    }

    /// Drag divider `divider` of split view `id` with the real pointer,
    /// from its centre to `position` points from the split view's leading
    /// edge, in steps, as the user would.
    pub(super) fn drag_divider(
        &mut self,
        id: WidgetId,
        divider: usize,
        position: f32,
    ) -> DriverResult {
        let frame = {
            let state = self.shared.state.borrow();
            match state.widgets.get(&id).map(|e| &e.native) {
                Some(Native::Split(split)) => split.divider_frame(divider),
                _ => return Err(format!("{id} is not a split view")),
            }
        }
        .ok_or_else(|| format!("{id} shows no divider {divider}"))?;
        let (window, (ox, oy)) = self.split_in_window(id)?;
        let from = frame.x + frame.width / 2.0;
        let y = oy + frame.y + frame.height / 2.0;
        let press = PointerPress::new(PointerButton::Primary);
        self.move_with(window, ox + from, y, Modifiers::NONE)?;
        self.pump(std::time::Duration::from_millis(30));
        self.button_in_window(window, ox + from, y, press, true)?;
        self.pump(std::time::Duration::from_millis(30));
        const STEPS: usize = 6;
        // The line is at the hit area's centre less half its thickness.
        let to = position + aluminium_core::protocol::SPLIT_DIVIDER_THICKNESS / 2.0;
        for step in 1..=STEPS {
            let x = from + (to - from) * step as f32 / STEPS as f32;
            self.move_with(window, ox + x, y, Modifiers::NONE)?;
            self.pump(std::time::Duration::from_millis(20));
        }
        self.button_in_window(window, ox + to, y, press, false)?;
        self.pump(std::time::Duration::from_millis(50));
        Ok(())
    }

    /// The frames split view `id` shows its panes at (`None` for a
    /// collapsed pane), in its own coordinates, and its dividers' hit
    /// areas.
    pub fn split_frames(&self, id: WidgetId) -> Option<SplitFrames> {
        let state = self.shared.state.borrow();
        let Native::Split(split) = &state.widgets.get(&id)?.native else {
            return None;
        };
        let count = split.panes().len();
        let panes = (0..count)
            .map(|i| {
                let pane = split.pane(i)?;
                pane.is_visible()
                    .then(|| split.canvas.frame_of(&pane))
                    .flatten()
            })
            .collect();
        let dividers = (0..count.saturating_sub(1))
            .map(|i| split.divider_frame(i))
            .collect();
        Some((panes, dividers))
    }

    /// Resize `window` so its content (the root canvas) is `width` x
    /// `height`, as dragging its edge would, and wait for the allocation.
    /// The default size is the whole window (header bar, menu bar and the
    /// client-side frame), so it changes by the content's difference.
    pub(super) fn resize_content(
        &mut self,
        window: WindowId,
        width: f32,
        height: f32,
    ) -> DriverResult {
        let (gtk_window, root) = {
            let state = self.shared.state.borrow();
            let entry = state
                .windows
                .get(&window)
                .ok_or_else(|| format!("no window {window:?}"))?;
            (entry.window.clone(), entry.root.clone())
        };
        let want = (width.round() as i32, height.round() as i32);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        // Twice at most: a first step can land on a size the window
        // manager or a minimum adjusts.
        for _ in 0..2 {
            let (dw, dh) = (want.0 - root.width(), want.1 - root.height());
            if (dw, dh) == (0, 0) {
                break;
            }
            let (default_w, default_h) = gtk_window.default_size();
            gtk_window.set_default_size(default_w + dw, default_h + dh);
            while std::time::Instant::now() < deadline && (root.width(), root.height()) != want {
                self.pump(std::time::Duration::from_millis(20));
            }
        }
        self.pump(std::time::Duration::from_millis(20));
        Ok(())
    }

    /// Click toolbar item `item` of `window` as the user would: a button
    /// is clicked, a toggle flipped, a primary-menu entry activated, a
    /// search field's Return pressed. A disabled item does nothing.
    pub(super) fn click_toolbar(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        let (data, widget) = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .ok_or_else(|| format!("no window {window:?}"))?
            .chrome
            .item(item)
            .ok_or_else(|| format!("{window:?} has no toolbar item {item:?}"))?;
        if !data.enabled {
            return Ok(());
        }
        match widget {
            ItemWidget::Button(b) => b.emit_clicked(),
            ItemWidget::Toggle(t) => t.set_active(!t.is_active()),
            ItemWidget::MenuEntry(a) => a.activate(None),
            ItemWidget::Search(s) => s.emit_activate(),
            ItemWidget::Decoration(_) => return Err(format!("{item:?} is not clickable")),
        }
        self.pump(std::time::Duration::from_millis(50));
        Ok(())
    }

    /// Replace the text of search item `item` of `window`, as typing would
    /// (one `ToolbarSearchChanged`). The test kit's
    /// `Input::TypeInToolbarSearch` forwards here by this name.
    pub fn type_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        text: &str,
    ) -> DriverResult {
        let widget = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .and_then(|w| w.chrome.item(item))
            .map(|(_, w)| w);
        match widget {
            Some(ItemWidget::Search(entry)) => {
                entry.set_text(text);
                self.pump(std::time::Duration::from_millis(50));
                Ok(())
            }
            _ => Err(format!("{item:?} is not a search item of {window:?}")),
        }
    }

    /// Set the input method's marked (preedit) text at the caret of search
    /// item `item` of `window`, which must have had focus; it starts a
    /// composition or changes the open one. Empty: cancel it.
    pub fn compose_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        preedit: &str,
    ) -> DriverResult {
        let im = self.toolbar_input_method(window, item)?;
        match preedit.is_empty() {
            true => im.cancel(),
            false => im.set_preedit(preedit),
        }
        self.pump(std::time::Duration::from_millis(50));
        Ok(())
    }

    /// The marked text of search item `item` of `window`, while a
    /// composition is open.
    pub fn toolbar_marked_text(&self, window: WindowId, item: ToolbarItemId) -> Option<String> {
        let im = self.toolbar_input_method(window, item).ok()?;
        let preedit = im.preedit();
        (!preedit.is_empty()).then_some(preedit)
    }

    /// Whether the input method of search item `item` commits its marked
    /// text when it is reset, as some do, instead of dropping it.
    pub fn commit_toolbar_search_on_reset(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        commit: bool,
    ) -> DriverResult {
        self.toolbar_input_method(window, item)?
            .commit_on_reset(commit);
        Ok(())
    }

    fn toolbar_input_method(
        &self,
        window: WindowId,
        item: ToolbarItemId,
    ) -> Result<super::test_im::TestIm, String> {
        let state = self.shared.state.borrow();
        let entry = state.windows.get(&window);
        let Some((_, ItemWidget::Search(entry))) = entry.and_then(|w| w.chrome.item(item)) else {
            return Err(format!("{item:?} is not a search item of {window:?}"));
        };
        let text = entry.delegate().expect("a search entry's text widget");
        super::test_im::TestIm::for_widget(text.upcast_ref())
            .ok_or_else(|| format!("{item:?} has no input method: it never had focus"))
    }

    /// `window`'s content: the root canvas its widgets are placed in, and
    /// what [`capture`](Self::capture) paints (the header bar and menu bar
    /// are outside it).
    pub fn content_root(&self, window: WindowId) -> Option<gtk4::Widget> {
        Some(
            self.shared
                .state
                .borrow()
                .windows
                .get(&window)?
                .root
                .clone()
                .upcast(),
        )
    }

    /// The title and subtitle `window`'s header bar shows.
    pub fn window_titles(&self, window: WindowId) -> Option<(String, String)> {
        Some(
            self.shared
                .state
                .borrow()
                .windows
                .get(&window)?
                .chrome
                .titles(),
        )
    }

    /// The style `window` was created with.
    pub fn window_style(&self, window: WindowId) -> Option<WindowStyle> {
        Some(
            self.shared
                .state
                .borrow()
                .windows
                .get(&window)?
                .chrome
                .style(),
        )
    }

    /// `window`'s header bar (`AdwHeaderBar` or `GtkHeaderBar`).
    pub fn header_bar(&self, window: WindowId) -> Option<gtk4::Widget> {
        Some(
            self.shared
                .state
                .borrow()
                .windows
                .get(&window)?
                .chrome
                .header(),
        )
    }

    /// `window`'s primary menu button, when it shows one (libadwaita).
    pub fn primary_menu(&self, window: WindowId) -> Option<gtk4::MenuButton> {
        self.shared
            .state
            .borrow()
            .windows
            .get(&window)?
            .chrome
            .primary_menu()
    }

    /// `window`'s toolbar items, in order, with the widget each is shown
    /// as (`None` for a primary-menu entry).
    pub fn toolbar_widgets(
        &self,
        window: WindowId,
    ) -> Vec<(NativeToolbarItem, Option<gtk4::Widget>)> {
        let state = self.shared.state.borrow();
        let Some(entry) = state.windows.get(&window) else {
            return Vec::new();
        };
        entry
            .chrome
            .items()
            .into_iter()
            .map(|(item, widget)| {
                let shown = match widget {
                    ItemWidget::Button(b) => Some(b.upcast()),
                    ItemWidget::Toggle(t) => Some(t.upcast()),
                    ItemWidget::Search(s) => Some(s.upcast()),
                    ItemWidget::Decoration(w) => Some(w),
                    ItemWidget::MenuEntry(_) => None,
                };
                (item, shown)
            })
            .collect()
    }

    /// Whether toolbar item `item` of `window` shows as checked: a toggle's
    /// state, or a primary-menu entry's check mark (its action's boolean
    /// state). `None` for an item that shows no checked state.
    pub fn toolbar_item_checked(&self, window: WindowId, item: ToolbarItemId) -> Option<bool> {
        let state = self.shared.state.borrow();
        let (_, widget) = state.windows.get(&window)?.chrome.item(item)?;
        match widget {
            ItemWidget::Toggle(t) => Some(t.is_active()),
            ItemWidget::MenuEntry(a) => a.state()?.get::<bool>(),
            _ => None,
        }
    }

    /// The insets `window` last reported to its core with
    /// `WindowInsetsChanged` (a full-size window's header bar band), or
    /// `None` before it reported any.
    pub fn reported_window_insets(
        &self,
        window: WindowId,
    ) -> Option<aluminium_core::protocol::WindowInsets> {
        let state = self.shared.state.borrow();
        state.windows.get(&window)?.chrome.reported_insets()
    }

    /// The symbolic icon name `icon` is shown with, and every icon the
    /// backend maps (for tests that load each).
    pub fn symbolic_icon_names() -> Vec<(Icon, &'static str)> {
        super::icons::ALL
            .iter()
            .filter_map(|icon| Some((*icon, super::icons::name(*icon)?)))
            .collect()
    }

    /// Whether this driver runs with libadwaita (the feature and
    /// `ALUMINIUM_GTK_ADWAITA`).
    pub fn uses_libadwaita() -> bool {
        super::adw::enabled()
    }

    /// The process-wide libadwaita resources backend instances hold: the
    /// role-rule CSS providers installed (one per display at most) and the
    /// style-manager handlers connected (none once every instance is
    /// dropped). `(0, 0)` without libadwaita.
    pub fn libadwaita_resources() -> (usize, usize) {
        super::adw::resources()
    }
}
