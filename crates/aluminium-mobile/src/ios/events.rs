//! Main run-loop sources and per-window UIKit traits.
use super::*;
use aluminium_core::{Environment, WindowAppearance, WindowBackground};
use objc2_core_foundation::{kCFRunLoopCommonModes, CFRunLoop};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_ui_kit::{
    UIAccessibilityDarkerSystemColorsEnabled,
    UIAccessibilityDarkerSystemColorsStatusDidChangeNotification,
    UIAccessibilityIsReduceMotionEnabled, UIAccessibilityReduceMotionStatusDidChangeNotification,
    UIUserInterfaceStyle,
};

struct Geometry(Weak<Shared>);

impl aluminium_core::protocol::NativeGeometry for Geometry {
    fn scroll_offset(&self, id: WidgetId) -> Option<(f32, f32)> {
        let state = self.0.upgrade()?;
        let widgets = state.widgets.borrow();
        let NativeWidget::Scroll(scroll) = &widgets.get(&id.0)?.native else {
            return None;
        };
        let point = scroll.contentOffset();
        Some((point.x as f32, point.y as f32))
    }
}

impl Shared {
    pub(super) fn install_sources(self: &Rc<Self>) {
        self.core.set_native_geometry(Geometry(Rc::downgrade(self)));
        // Only the identity crosses threads. RUNNING's app lives for the
        // process, but successive test drivers must not wake each other.
        let identity = Rc::as_ptr(self) as usize;
        self.core.set_waker(move || {
            let Some(main) = CFRunLoop::main() else {
                return;
            };
            let block = RcBlock::new(move || {
                if let Some(app) = RUNNING.get().filter(|s| Rc::as_ptr(s) as usize == identity) {
                    app.dispatch(Event::Wake);
                }
            });
            // SAFETY: the run loop copies the block. Both calls are
            // thread-safe and the mode is an immutable system constant.
            unsafe { main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block)) };
            main.wake_up();
        });
        // SAFETY: these notification names are UIKit constants. The
        // target implements this selector and is retained by the app.
        unsafe {
            for name in [
                UIAccessibilityReduceMotionStatusDidChangeNotification,
                UIAccessibilityDarkerSystemColorsStatusDidChangeNotification,
            ] {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &self.proxy(),
                    sel!(preferencesChanged:),
                    Some(name),
                    None,
                );
            }
        }
    }

    pub(super) fn start_timer(self: &Rc<Self>, id: u64, ms: u64) {
        self.stop_timer(id);
        let weak = Rc::downgrade(self);
        let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(state) = weak.upgrade() {
                state.dispatch(Event::Tick { id });
            }
        });
        // SAFETY: the repeating timer copies its block and runs only on
        // the main loop. Common modes include scroll tracking.
        let timer = unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(
                ms.max(1) as f64 / 1000.0,
                true,
                &tick,
            );
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        self.timers.borrow_mut().insert(id, timer);
    }

    pub(super) fn stop_timer(&self, id: u64) {
        if let Some(timer) = self.timers.borrow_mut().remove(&id) {
            timer.invalidate();
        }
    }

    pub(super) fn stop_sources(&self) {
        self.repeat.take();
        for (_, timer) in self.timers.borrow_mut().drain() {
            timer.invalidate();
        }
        // SAFETY: this object registered only for the preference changes above.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(&self.proxy()) };
    }

    pub(super) fn report_environment(self: &Rc<Self>) {
        let mut env = Environment::default();
        env.reduce_motion = UIAccessibilityIsReduceMotionEnabled();
        env.increase_contrast = UIAccessibilityDarkerSystemColorsEnabled();
        self.dispatch(Event::EnvironmentChanged(env));
    }

    pub(super) fn set_appearance(self: &Rc<Self>, id: WindowId, appearance: WindowAppearance) {
        let Some(window) = self.windows.borrow().get(&id.0).map(|entry| {
            entry.appearance.set(appearance);
            entry.window.clone()
        }) else {
            return;
        };
        let style = match appearance {
            WindowAppearance::Light => UIUserInterfaceStyle::Light,
            WindowAppearance::Dark => UIUserInterfaceStyle::Dark,
            _ => match self.system_appearance.get() {
                Some(Appearance::Dark) => UIUserInterfaceStyle::Dark,
                Some(_) => UIUserInterfaceStyle::Light,
                None => UIUserInterfaceStyle::Unspecified,
            },
        };
        window.setOverrideUserInterfaceStyle(style);
        self.report_appearance(id);
    }

    pub(super) fn report_appearance(self: &Rc<Self>, window: WindowId) {
        let appearance = {
            let windows = self.windows.borrow();
            let Some(entry) = windows.get(&window.0) else {
                return;
            };
            // SAFETY: read the effective trait of the live UIKit window.
            let style = unsafe { entry.window.traitCollection().userInterfaceStyle() };
            let appearance = if style == UIUserInterfaceStyle::Dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            if entry.reported.replace(Some(appearance)) == Some(appearance) {
                return;
            }
            appearance
        };
        self.dispatch(Event::WindowAppearanceChanged { window, appearance });
    }

    pub(super) fn set_background(&self, id: WindowId, background: WindowBackground) {
        let Some(root) = self
            .windows
            .borrow()
            .get(&id.0)
            .and_then(|entry| entry.controller.view())
        else {
            return;
        };
        let color = match background {
            WindowBackground::Solid(value) => {
                let c = resolve_color(value);
                UIColor::colorWithRed_green_blue_alpha(
                    c.r as CGFloat / 255.,
                    c.g as CGFloat / 255.,
                    c.b as CGFloat / 255.,
                    c.a as CGFloat / 255.,
                )
            }
            _ => UIColor::systemBackgroundColor(),
        };
        root.setBackgroundColor(Some(&color));
    }

    pub(super) fn scroll_to_visible(&self, id: WidgetId) {
        use aluminium_core::protocol::least_scroll;
        let Some(target) = self
            .widgets
            .borrow()
            .get(&id.0)
            .map(|w| Retained::<UIView>::from(w.native.view()))
        else {
            return;
        };
        let mut parent = target.superview();
        while let Some(view) = parent {
            if let Some(scroll) = view.downcast_ref::<UIScrollView>() {
                let frame = target.convertRect_toView(target.bounds(), Some(scroll));
                let bounds = scroll.bounds();
                let size = scroll.contentSize();
                let offset = |value, page, start, length, total| {
                    least_scroll(
                        value as f32,
                        page as f32,
                        start as f32,
                        length as f32,
                        total as f32,
                    ) as CGFloat
                };
                scroll.setContentOffset_animated(
                    CGPoint::new(
                        offset(
                            bounds.origin.x,
                            bounds.size.width,
                            frame.origin.x,
                            frame.size.width,
                            size.width,
                        ),
                        offset(
                            bounds.origin.y,
                            bounds.size.height,
                            frame.origin.y,
                            frame.size.height,
                            size.height,
                        ),
                    ),
                    false,
                );
            }
            parent = view.superview();
        }
    }
}
