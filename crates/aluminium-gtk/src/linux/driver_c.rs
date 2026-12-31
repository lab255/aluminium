//! [`GtkTestDriver`]'s hooks for menus, alerts, pointer input and the
//! presentation primitives. Input goes through the X server (XTEST): GTK
//! picks the target and runs its own controllers, popovers and dialogs,
//! as for a user. Each input hook fails with a message when the display
//! takes no injected input (Wayland).

use super::driver::{deliver, key_press_on, move_pointer_to, move_pointer_to_point, real_pointer};
use super::native::Native;
use super::{alerts, menu, GtkTestDriver};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::{Key, Modifiers, Rect, Rgba, WidgetId, WindowId};
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use std::time::Duration;

/// A window's pixels, read back from GTK's renderer.
#[derive(Clone, Debug)]
pub struct Capture {
    /// In device pixels: the content's logical size times the window's
    /// scale.
    pub width: usize,
    pub height: usize,
    /// Unpremultiplied RGBA, row by row.
    pub pixels: Vec<u8>,
}

impl Capture {
    /// The pixel at `(x, y)`, or `None` outside the capture.
    pub fn pixel(&self, x: usize, y: usize) -> Option<Rgba> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) * 4;
        let p = &self.pixels[i..i + 4];
        Some(Rgba::new(p[0], p[1], p[2], p[3]))
    }
}

/// Every descendant of `root` (popovers included: they are children of
/// the widget they point at), depth first.
fn descendants(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        let mut child = widget.last_child();
        while let Some(current) = child {
            child = current.prev_sibling();
            stack.push(current.clone());
        }
        out.push(widget);
    }
    out
}

fn in_popover(widget: &gtk4::Widget) -> bool {
    widget.ancestor(gtk4::Popover::static_type()).is_some()
}

/// The mapped label showing `text` under `root`, inside a popover or not.
fn mapped_label(root: &gtk4::Widget, text: &str, popover: bool) -> Option<gtk4::Widget> {
    descendants(root).into_iter().find(|w| {
        w.is_mapped()
            && in_popover(w) == popover
            && w.downcast_ref::<gtk4::Label>()
                .is_some_and(|l| l.text().as_str() == text)
    })
}

/// Click `widget`'s centre with button `button` through the X server.
fn real_click(widget: &gtk4::Widget, button: u8) -> Result<(), String> {
    let pointer =
        real_pointer(widget).ok_or("the display takes no injected input (needs X11 with XTEST)")?;
    move_pointer_to(&pointer, widget);
    pointer.button(button, true);
    pointer.button(button, false);
    deliver(&widget.display());
    Ok(())
}

/// The labels of a menu model, depth first: items, and submenu titles
/// followed by their own labels indented by two spaces; sections are
/// separated by a `---` line.
fn model_lines(model: &gio::MenuModel, depth: usize, out: &mut Vec<String>) {
    for i in 0..model.n_items() {
        let label = model
            .item_attribute_value(i, "label", None)
            .and_then(|v| v.get::<String>());
        let section = model.item_link(i, "section");
        let submenu = model.item_link(i, "submenu");
        if let Some(section) = section {
            if !out.is_empty() && i > 0 {
                out.push(format!("{}---", "  ".repeat(depth)));
            }
            model_lines(&section, depth, out);
            continue;
        }
        let mut line = format!("{}{}", "  ".repeat(depth), label.unwrap_or_default());
        if let Some(accel) = model
            .item_attribute_value(i, "accel", None)
            .and_then(|v| v.get::<String>())
        {
            line.push_str(&format!(" [{accel}]"));
        }
        out.push(line);
        if let Some(submenu) = submenu {
            model_lines(&submenu, depth + 1, out);
        }
    }
}

/// The action name of the item at `path` in `model`: each segment a label
/// (sections are looked through), the last an item's.
fn find_action(model: &gio::MenuModel, path: &[&str]) -> Option<String> {
    let (first, rest) = path.split_first()?;
    for i in 0..model.n_items() {
        if let Some(section) = model.item_link(i, "section") {
            if let Some(found) = find_action(&section, path) {
                return Some(found);
            }
            continue;
        }
        let label = model
            .item_attribute_value(i, "label", None)
            .and_then(|v| v.get::<String>());
        if label.as_deref() != Some(*first) {
            continue;
        }
        if rest.is_empty() {
            return model
                .item_attribute_value(i, "action", None)
                .and_then(|v| v.get::<String>());
        }
        return find_action(&model.item_link(i, "submenu")?, rest);
    }
    None
}

impl GtkTestDriver {
    // ---- menu bar ---------------------------------------------------------

    /// The menu bar `window` shows, read from its `GtkPopoverMenuBar`'s
    /// model (see `model_lines`); `None` when it shows none.
    pub fn menu_bar_lines(&self, window: WindowId) -> Option<Vec<String>> {
        let state = self.shared.state.borrow();
        let entry = state.windows.get(&window)?;
        let model = match entry.chrome.app_menus() {
            Some(model) => model,
            None => entry.menu.bar.clone()?.menu_model()?,
        };
        let mut out = Vec::new();
        model_lines(&model, 0, &mut out);
        Some(out)
    }

    /// Move the native window `window` (an alert's or a panel's, say) to
    /// `(x, y)` on the screen, as the user dragging it would: without a
    /// window manager every window opens at the origin, overlapping.
    pub fn place_native_window(
        &mut self,
        window: &gtk4::Window,
        x: i32,
        y: i32,
    ) -> Result<(), String> {
        let pointer =
            real_pointer(window.upcast_ref()).ok_or("the display takes no injected input")?;
        let surface = window.surface().ok_or("the window has no surface")?;
        let xid = super::xtest::xid(&surface).ok_or("not an X11 window")?;
        pointer.move_window(xid, x, y);
        self.pump(Duration::from_millis(100));
        Ok(())
    }

    /// Give `window`'s X11 window this size, whatever the content needs, as
    /// a tiling window manager may (X11 only): GTK then shows only part of
    /// the content. Pump afterwards, and ask again with another size if the
    /// window did not change: GTK first goes back to its own minimum.
    pub fn squeeze_window(
        &mut self,
        window: WindowId,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let window = self.window(window).ok_or("no such window")?;
        let pointer =
            real_pointer(window.upcast_ref()).ok_or("the display takes no injected input")?;
        let surface = window.surface().ok_or("the window has no surface")?;
        let xid = super::xtest::xid(&surface).ok_or("not an X11 window")?;
        pointer.resize_window(xid, width, height);
        Ok(())
    }

    /// The visible windows of GTK's own file choosers (no portal), with
    /// their titles.
    pub fn file_chooser_windows(&self) -> Vec<gtk4::Window> {
        gtk4::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk4::Window>().ok())
            .filter(|w| {
                // GTK 4.10 deprecated GtkFileChooser for applications.
                #[allow(deprecated)]
                let chooser = w.is::<gtk4::FileChooser>();
                w.is_visible() && chooser
            })
            .collect()
    }

    /// Cancel GTK's file chooser `window` as the user would, with real
    /// input: bring it to the top and click its Cancel button.
    pub fn cancel_file_chooser(&mut self, window: &gtk4::Window) -> Result<(), String> {
        // On top first, as the user's click would find it.
        let pointer =
            real_pointer(window.upcast_ref()).ok_or("the display takes no injected input")?;
        let surface = window.surface().ok_or("the chooser has no surface")?;
        pointer.activate(super::xtest::xid(&surface).ok_or("not an X11 window")?);
        drop(pointer);
        self.pump(Duration::from_millis(100));
        let target = descendants(window.upcast_ref())
            .into_iter()
            .find(|w| {
                w.is_mapped()
                    && w.downcast_ref::<gtk4::Button>()
                        .is_some_and(|b| b.label().is_some_and(|l| l.replace('_', "") == "Cancel"))
            })
            .ok_or("no Cancel button in the chooser")?;
        real_click(&target, 1)?;
        self.pump(Duration::from_millis(200));
        Ok(())
    }

    /// How many times the system palette has been read from the theme
    /// (on this thread, by every backend instance). An ordinary batch
    /// reads nothing; a theme or appearance change reads once.
    pub fn palette_reads(&self) -> usize {
        super::palette::reads()
    }

    /// Whether the bar item at `path` (menu titles, then the item's label)
    /// in `window` is enabled, and its check state (`None` for an item
    /// without one), as GTK's action holds them.
    pub fn menu_item_state(&self, window: WindowId, path: &[&str]) -> Option<(bool, Option<bool>)> {
        let state = self.shared.state.borrow();
        let entry = state.windows.get(&window)?;
        let model = match entry.chrome.app_menus() {
            Some(model) => model,
            None => entry.menu.bar.as_ref()?.menu_model()?,
        };
        let action = find_action(&model, path)?;
        let name = action.strip_prefix("alu.")?;
        let action = entry.menu.actions.lookup_action(name)?;
        Some((
            action.is_enabled(),
            action.state().and_then(|s| s.get::<bool>()),
        ))
    }

    /// Choose a menu bar item in `window` with real clicks: the top-level
    /// title, then each submenu title, then the item, by their labels.
    /// With libadwaita the menus are the primary menu's submenus: its
    /// button is clicked first, then every title in `path`.
    pub fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> Result<(), String> {
        let (bar, primary, gtk_window) = {
            let state = self.shared.state.borrow();
            let entry = state.windows.get(&window).ok_or("no such window")?;
            (
                entry.menu.bar.clone(),
                entry
                    .chrome
                    .app_menus()
                    .and_then(|_| entry.chrome.primary_menu()),
                entry.window.clone(),
            )
        };
        if let Some(button) = primary {
            real_click(button.upcast_ref(), 1)?;
            self.pump(Duration::from_millis(150));
            for segment in path {
                let label = mapped_label(gtk_window.upcast_ref(), segment, true)
                    .ok_or_else(|| format!("no item {segment:?} in the primary menu"))?;
                real_click(&label, 1)?;
                self.pump(Duration::from_millis(150));
            }
            return Ok(());
        }
        let top = bar.ok_or("the window has no menu bar")?;
        let (first, rest) = path.split_first().ok_or("empty path")?;
        let title = mapped_label(top.upcast_ref(), first, false)
            .ok_or_else(|| format!("no menu {first:?} in the bar"))?;
        real_click(&title, 1)?;
        self.pump(Duration::from_millis(150));
        for segment in rest {
            let label = mapped_label(gtk_window.upcast_ref(), segment, true)
                .ok_or_else(|| format!("no item {segment:?} in the open menu"))?;
            real_click(&label, 1)?;
            self.pump(Duration::from_millis(150));
        }
        Ok(())
    }

    // ---- context menus ----------------------------------------------------

    /// A real secondary click at the centre of widget `id`.
    pub fn secondary_click(&mut self, id: WidgetId) -> Result<(), String> {
        let root = self.native_widget(id).ok_or("unknown widget")?;
        real_click(&root, 3)
    }

    /// The context menu on screen: its widget and opening.
    pub fn context_menu(&self) -> Option<(WidgetId, u64)> {
        menu::shown_context(&self.shared)
            .filter(|c| c.popover().is_visible())
            .map(|c| (c.widget, c.opening))
    }

    /// The context menu's popover, while it is on screen.
    pub fn context_menu_popover(&self) -> Option<gtk4::PopoverMenu> {
        menu::shown_context(&self.shared)
            .filter(|c| c.popover().is_visible())
            .map(|c| c.popover().clone())
    }

    /// The context menu's lines (see `model_lines`).
    pub fn context_menu_lines(&self) -> Vec<String> {
        let Some(context) = menu::shown_context(&self.shared) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(model) = context.popover().menu_model() {
            model_lines(&model, 0, &mut out);
        }
        out
    }

    /// Where the context menu points, in its window content's coordinates.
    pub fn context_menu_point(&self) -> Option<(i32, i32)> {
        let context = menu::shown_context(&self.shared)?;
        let rect = context.popover().pointing_to().1;
        Some((rect.x(), rect.y()))
    }

    /// Choose an item of the context menu on screen with real clicks
    /// (submenu titles, then the item).
    pub fn choose_context_menu_item(&mut self, path: &[&str]) -> Result<(), String> {
        let context = menu::shown_context(&self.shared).ok_or("no context menu on screen")?;
        let popover: gtk4::Widget = context.popover().clone().upcast();
        for segment in path {
            let label = descendants(&popover)
                .into_iter()
                .find(|w| {
                    w.is_mapped()
                        && w.downcast_ref::<gtk4::Label>()
                            .is_some_and(|l| l.text().as_str() == *segment)
                })
                .ok_or_else(|| format!("no item {segment:?} in the context menu"))?;
            real_click(&label, 1)?;
            self.pump(Duration::from_millis(150));
        }
        Ok(())
    }

    /// Dismiss the context menu on screen with a real Escape.
    pub fn dismiss_context_menu(&mut self) -> Result<(), String> {
        let context = menu::shown_context(&self.shared).ok_or("no context menu on screen")?;
        let popover: gtk4::Widget = context.popover().clone().upcast();
        real_pointer(&popover).ok_or("the display takes no injected input")?;
        key_press_on(&popover, Key::Escape, Modifiers::NONE);
        Ok(())
    }

    // ---- alerts -----------------------------------------------------------

    /// The alerts on screen: id, window (`None` for an alert with no
    /// window) and button titles in screen order.
    pub fn alerts(&self) -> Vec<(u64, Option<WindowId>, Vec<String>)> {
        self.shared
            .alerts
            .borrow()
            .shown
            .iter()
            .map(|a| (a.id, a.window, a.titles.clone()))
            .collect()
    }

    /// The title of alert `id`, while it is on screen.
    pub fn alert_title(&self, id: u64) -> Option<String> {
        self.shared
            .alerts
            .borrow()
            .shown
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.title.clone())
    }

    /// The window of alert `id` (GTK's dialog), while it is on screen.
    pub fn alert_window(&self, id: u64) -> Option<gtk4::Window> {
        self.shared
            .alerts
            .borrow()
            .shown
            .iter()
            .find(|a| a.id == id)?
            .dialog
            .clone()
    }

    /// How often the app asked for the focus for a window it brought to the
    /// front. What comes of it is the window manager's decision.
    pub fn activations(&self) -> u32 {
        self.shared.activations.get()
    }

    /// The `_NET_WM_USER_TIME` of window `id`, which tells an X11 window
    /// manager whether to focus it when it maps (0: not).
    pub fn window_user_time(&self, id: WindowId) -> Option<u32> {
        use gtk4::prelude::*;
        super::xtest::user_time(&self.window(id)?.surface()?)
    }

    /// The widget that draws alert `id` while it is on screen: libadwaita's
    /// dialog (inside the alert's window), or GTK's dialog window.
    pub fn alert_widget(&self, id: u64) -> Option<gtk4::Widget> {
        let alerts = self.shared.alerts.borrow();
        let alert = alerts.shown.iter().find(|a| a.id == id)?;
        #[cfg(feature = "libadwaita")]
        if let Some(dialog) = &alert.adw_dialog {
            return Some(dialog.clone().upcast());
        }
        alert.dialog.clone().map(|w| w.upcast())
    }

    /// Answer alert `id` as the user would, with real input: click the
    /// button at index `button` (into the buttons as sent), or press
    /// Escape for `None`.
    pub fn respond_to_alert(&mut self, id: u64, button: Option<usize>) -> Result<(), String> {
        let title = {
            let alerts = self.shared.alerts.borrow();
            let alert: &alerts::ShownAlert = alerts
                .shown
                .iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("alert {id} is not on screen"))?;
            let title = match button {
                Some(index) => {
                    let position = alert
                        .order
                        .iter()
                        .position(|&i| i == index)
                        .ok_or_else(|| format!("alert {id} has no button {index}"))?;
                    Some(alert.titles[position].clone())
                }
                None => None,
            };
            title
        };
        let dialog = self
            .alert_widget(id)
            .ok_or("the alert's dialog was not found")?;
        match title {
            Some(title) => {
                let target = descendants(&dialog)
                    .into_iter()
                    .find(|w| {
                        w.is_mapped()
                            && w.downcast_ref::<gtk4::Button>()
                                .is_some_and(|b| b.label().as_deref() == Some(title.as_str()))
                    })
                    .ok_or_else(|| format!("no button {title:?} in the alert"))?;
                real_click(&target, 1)
            }
            None => {
                real_pointer(&dialog).ok_or("the display takes no injected input")?;
                key_press_on(&dialog, Key::Escape, Modifiers::NONE);
                Ok(())
            }
        }
    }

    /// Press `key` in alert `id` with a real key event, as the user would.
    /// A key that answers nothing leaves it up.
    pub fn press_alert_key(&mut self, id: u64, key: Key) -> Result<(), String> {
        let dialog = self
            .alert_widget(id)
            .ok_or_else(|| format!("alert {id} is not on screen"))?;
        real_pointer(&dialog).ok_or("the display takes no injected input")?;
        key_press_on(&dialog, key, Modifiers::NONE);
        Ok(())
    }

    // ---- file dialogs -----------------------------------------------------

    /// GTK's own file choosers on screen (used when there is no file
    /// chooser portal): each one's action (open, save, select folder) and
    /// whether it lets the user choose several items. A portal's chooser is
    /// another process and is not listed.
    pub fn file_choosers(&self) -> Vec<(gtk4::FileChooserAction, bool)> {
        gtk4::Window::list_toplevels()
            .into_iter()
            .filter(|w| w.is_visible())
            .filter_map(|w| {
                // GTK 4.10 deprecated GtkFileChooser for applications; it
                // is still what GtkFileDialog shows without a portal.
                #[allow(deprecated)]
                let chooser = w.dynamic_cast_ref::<gtk4::FileChooser>()?;
                #[allow(deprecated)]
                Some((chooser.action(), chooser.selects_multiple()))
            })
            .collect()
    }

    // ---- pointer ----------------------------------------------------------

    /// Move the real pointer to `(x, y)` in widget `id`'s coordinates (its
    /// frame's; may be outside it, within its window).
    pub fn pointer_move(&mut self, id: WidgetId, x: f32, y: f32) -> Result<(), String> {
        let root = self.native_widget(id).ok_or("unknown widget")?;
        let pointer = real_pointer(&root).ok_or("the display takes no injected input")?;
        move_pointer_to_point(&pointer, &root, (x, y));
        deliver(&root.display());
        Ok(())
    }

    /// Move the real pointer to `(x, y)` in `widget`'s coordinates: a GTK
    /// widget the core has no id for (a window's header bar).
    pub fn pointer_move_over(
        &mut self,
        widget: &gtk4::Widget,
        x: f32,
        y: f32,
    ) -> Result<(), String> {
        let pointer = real_pointer(widget).ok_or("the display takes no injected input")?;
        move_pointer_to_point(&pointer, widget, (x, y));
        deliver(&widget.display());
        Ok(())
    }

    /// What `window` asked the window manager for (maximise, full screen,
    /// minimise) while `during` ran, seen on the root window as a window
    /// manager sees it; an error off X11.
    pub fn window_manager_requests(
        &mut self,
        window: WindowId,
        during: impl FnOnce(&mut Self),
    ) -> Result<Vec<super::xtest::WmRequest>, String> {
        let gtk_window = self.window(window).ok_or("unknown window")?;
        let display = WidgetExt::display(&gtk_window);
        if display.type_().name() != "GdkX11Display" {
            return Err("not X11".into());
        }
        let xid = gtk_window
            .surface()
            .and_then(|s| super::xtest::xid(&s))
            .ok_or("not an X11 window")?;
        let watch = super::xtest::WmWatch::open(&display.name()).ok_or("no X connection")?;
        watch.drain();
        during(self);
        deliver(&display);
        Ok(watch
            .drain()
            .into_iter()
            .filter(|(w, _)| *w == xid)
            .map(|(_, r)| r)
            .collect())
    }

    /// Press (or release) X button `button` (1 primary, 2 middle, 3
    /// secondary) where the real pointer is.
    pub fn pointer_button(&mut self, button: u8, pressed: bool) -> Result<(), String> {
        let any = self
            .shared
            .state
            .borrow()
            .windows
            .values()
            .next()
            .map(|w| w.window.clone().upcast::<gtk4::Widget>())
            .ok_or("no window")?;
        let pointer = real_pointer(&any).ok_or("the display takes no injected input")?;
        pointer.button(button, pressed);
        deliver(&any.display());
        Ok(())
    }

    /// A finger (`finger`, any number) on a touch screen does `step` at
    /// `(x, y)` of the content of `window`.
    pub fn touch(
        &mut self,
        window: WindowId,
        finger: i32,
        step: super::xtouch::TouchStep,
        at: (f32, f32),
    ) -> Result<(), String> {
        let content = {
            let state = self.shared.state.borrow();
            let entry = state.windows.get(&window).ok_or("unknown window")?;
            entry.root.clone()
        };
        self.touch_widget(content.upcast_ref(), finger, step, at)
    }

    /// [`touch`](Self::touch), at `(x, y)` of `widget`: in a list that hangs
    /// from a control too, which has a surface of its own.
    pub fn touch_widget(
        &mut self,
        widget: &gtk4::Widget,
        finger: i32,
        step: super::xtouch::TouchStep,
        (x, y): (f32, f32),
    ) -> Result<(), String> {
        let native = widget.native().ok_or("not in a window")?;
        let surface = native.surface().ok_or("not realized")?;
        let at = widget
            .compute_point(&native, &gtk4::graphene::Point::new(x, y))
            .ok_or("not in its window")?;
        let (dx, dy) = native.surface_transform();
        let at = (f64::from(at.x()) + dx, f64::from(at.y()) + dy);
        // The server's pointer follows a finger that is the only one.
        let alone = self.fingers_down.iter().all(|other| *other == finger);
        match step {
            super::xtouch::TouchStep::End => self.fingers_down.remove(&finger),
            _ => self.fingers_down.insert(finger),
        };
        super::xtouch::send(&surface, finger, step, at, alone).ok_or("no X Input")?;
        deliver(&widget.display());
        Ok(())
    }

    /// The system takes finger `finger` of `window` away. The display has no
    /// such event to give GDK: this is what the backend does on one.
    pub fn touch_cancelled(&mut self, window: WindowId, finger: i32) {
        let gtk_window = self.shared.state.borrow().windows[&window].window.clone();
        // (GDK's name for a finger on X11 is its number.)
        let seat = WidgetExt::display(&gtk_window).default_seat();
        let by = super::pointer::By::finger(seat.as_ref(), finger as usize);
        super::touch::cancelled(&self.shared, gtk_window.upcast_ref(), by);
        self.fingers_down.remove(&finger);
        deliver(&WidgetExt::display(&gtk_window));
    }

    /// What the backend still has of fingers and presses, by kind: nothing
    /// once all have let go.
    pub fn still_pressed(&self) -> Vec<&'static str> {
        let shared = &self.shared;
        let presses = shared.held.pressed_count();
        let all = [
            ("finger", shared.fingers.borrow().len()),
            ("unheard finger", shared.unheard.borrow().len()),
            ("press", presses),
            ("down", shared.held.down_count()),
            ("slider", super::table::dragged_sliders(shared)),
        ];
        let all = all.into_iter();
        all.flat_map(|(kind, count)| std::iter::repeat_n(kind, count))
            .collect()
    }

    /// Whether widget `id` holds a pointer capture.
    pub fn captured(&self, id: WidgetId) -> bool {
        self.shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .and_then(|e| e.pointer.as_ref().map(|p| p.captured()))
            .unwrap_or(false)
    }

    /// The CSS cursor name GTK shows over widget `id` (`None`: the default).
    pub fn cursor(&self, id: WidgetId) -> Option<String> {
        let root = self.native_widget(id)?;
        root.cursor().and_then(|c| c.name()).map(|n| n.to_string())
    }

    // ---- presentation -----------------------------------------------------

    /// The frame GTK presents widget `id` at: its last `SetFrame`, or a
    /// value between that and the one before while a transaction animates.
    pub fn presented_frame(&self, id: WidgetId) -> Option<Rect> {
        let state = self.shared.state.borrow();
        let entry = state.widgets.get(&id)?;
        entry.container.frame_of(&entry.native.root())
    }

    /// Present widget `id` `dx` points right of its frame, as a canvas bug
    /// would (the core's frame is unchanged). For testing the frame check:
    /// [`GtkTestDriver::allocation_mismatches`] must report it.
    pub fn displace(&mut self, id: WidgetId, dx: f32) {
        let state = self.shared.state.borrow();
        let Some(entry) = state.widgets.get(&id) else {
            return;
        };
        let root = entry.native.root();
        if let Some(mut frame) = entry.container.frame_of(&root) {
            frame.x += dx;
            entry.container.set_frame(&root, frame);
        }
    }

    /// The opacity GTK presents widget `id` at.
    pub fn opacity(&self, id: WidgetId) -> Option<f64> {
        Some(self.native_widget(id)?.opacity())
    }

    /// A surface's presented background, corner radii and shadow (colour,
    /// offset and blur).
    pub fn surface_paint(&self, id: WidgetId) -> Option<SurfacePaint> {
        let state = self.shared.state.borrow();
        let Native::Surface { canvas, .. } = &state.widgets.get(&id)?.native else {
            return None;
        };
        let style = canvas.surface_style()?;
        Some(SurfacePaint {
            background: style.background.map(rgba),
            radii: style.radii,
            shadow: style.shadow.map(|s| (rgba(s.color), s.dx, s.dy, s.blur)),
        })
    }

    /// A shape's presented fill and stroke.
    pub fn shape_paint(&self, id: WidgetId) -> Option<ShapeColors> {
        let state = self.shared.state.borrow();
        let Native::Shape { shape, .. } = &state.widgets.get(&id)?.native else {
            return None;
        };
        let paint = shape.paint();
        Some(ShapeColors {
            fill: paint.fill.map(rgba),
            stroke: paint.stroke.map(|s| (rgba(s.color), s.width)),
        })
    }

    /// Render `window`'s content (its root canvas, everything the app
    /// drew; not the menu bar) with the window's own renderer and read the
    /// pixels back.
    pub fn capture(&self, window: WindowId) -> Option<Capture> {
        let (root, gtk_window) = {
            let state = self.shared.state.borrow();
            let entry = state.windows.get(&window)?;
            (entry.root.clone(), entry.window.clone())
        };
        // Device pixels: the content at the surface's scale, which is
        // fractional at a fractional output scale (1.25, where the widget
        // factor says 2).
        let scale = super::canvas::surface_scale(&gtk_window);
        let device = |logical: i32| (logical as f32 * scale).round() as i32;
        let (width, height) = (device(root.width()), device(root.height()));
        if width <= 0 || height <= 0 {
            return None;
        }
        let paintable = gtk4::WidgetPaintable::new(Some(&root));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let node = snapshot.to_node()?;
        let renderer = gtk_window.renderer()?;
        let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture = renderer.render_texture(&node, Some(&bounds));
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let (w, h) = (texture.width() as usize, texture.height() as usize);
        let mut pixels = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            pixels.extend_from_slice(&bytes[row * stride..row * stride + w * 4]);
        }
        Some(Capture {
            width: w,
            height: h,
            pixels,
        })
    }
}

/// A surface's presented paint, for [`GtkTestDriver::surface_paint`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SurfacePaint {
    pub background: Option<Rgba>,
    /// Top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    /// Colour, x offset, y offset, blur.
    pub shadow: Option<(Rgba, f32, f32, f32)>,
}

/// A shape's presented paint, for [`GtkTestDriver::shape_paint`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ShapeColors {
    pub fill: Option<Rgba>,
    /// Colour and width.
    pub stroke: Option<(Rgba, f32)>,
}

pub(super) fn rgba(color: gdk::RGBA) -> Rgba {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::new(
        byte(color.red()),
        byte(color.green()),
        byte(color.blue()),
        byte(color.alpha()),
    )
}
