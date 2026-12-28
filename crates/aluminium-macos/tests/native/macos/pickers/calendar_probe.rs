//! Temporary macOS 26 probe. Each case starts in its own process so that
//! an orphaned panel or event monitor cannot affect the next measurement.

use super::*;
use objc2_app_kit::NSScreen;

fn calendar() -> Option<Retained<NSWindow>> {
    NSApplication::sharedApplication(mtm())
        .windows()
        .iter()
        .find(|w| {
            w.isVisible()
                && w.class()
                    .name()
                    .to_bytes()
                    .ends_with(b"DatePickerOverlayPanel")
        })
}

fn label(window: &NSWindow) -> String {
    format!(
        "{}#{}",
        window.class().name().to_string_lossy(),
        window.windowNumber()
    )
}

fn responder(window: &NSWindow) -> String {
    let Some(first) = window.firstResponder() else {
        return "nil".into();
    };
    let container = first.downcast_ref::<NSView>().and_then(|v| v.window());
    format!(
        "{}@{:?}",
        first.class().name().to_string_lossy(),
        container.as_deref().map(label)
    )
}

pub(super) fn state(phase: &str, driver: &MacosTestDriver, field: &NSDatePicker) {
    let case = std::env::var("CALENDAR_CASE").unwrap_or_else(|_| "pickers".into());
    let app = NSApplication::sharedApplication(mtm());
    let host = driver.window(WINDOW).unwrap();
    let children: Vec<_> = host
        .childWindows()
        .map(|children| {
            children
                .iter()
                .map(|w| (label(&w), w.isVisible()))
                .collect()
        })
        .unwrap_or_default();
    let panel = calendar().map(|w| {
        (
            label(&w),
            w.parentWindow().as_deref().map(label),
            responder(&w),
        )
    });
    println!(
        "PROBE {case} {phase} active={} key={:?} main={:?} host={} key/can/visible={}/{}/{} first={} children={children:?} panel(parent,first)={panel:?} field(attached,enabled,hidden)={},{},{} value={} messages={:?}",
        app.isActive(), app.keyWindow().as_deref().map(label), app.mainWindow().as_deref().map(label),
        label(&host), host.isKeyWindow(), host.canBecomeKeyWindow(), host.isVisible(), responder(&host),
        field.window().is_some(), field.isEnabled(), field.isHiddenOrHasHiddenAncestor(), text_of(field),
        LOG.with_borrow(Clone::clone)
    );
}

fn activate(driver: &mut MacosTestDriver, field: &NSDatePicker) {
    let app = NSApplication::sharedApplication(mtm());
    let host = driver.window(WINDOW).unwrap();
    for i in 1..=5 {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        host.makeKeyAndOrderFront(None);
        driver.pump(SETTLE);
        state(&format!("make_key attempt {i}"), driver, field);
        if host.isKeyWindow() {
            break;
        }
    }
}

fn button(driver: &mut MacosTestDriver, name: &str) {
    let id = find_text(driver, name);
    driver.perform(id, NativeAction::Click);
}

fn post(window: &NSWindow, enter: bool) {
    let (code, text) = if enter { (36, "\r") } else { (53, "\u{1b}") };
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        post_key_event(window, kind, code, text);
    }
}

fn view() -> View {
    let date = signal(day("2024-10-16"));
    let enabled = signal(true);
    let hidden = signal(false);
    let around = signal(false);
    let there = signal(true);
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(shown_date(date))
        .child(TextInput::new())
        .child(Button::new("disable").on_click(move || enabled.set(false)))
        .child(Button::new("hide").on_click(move || hidden.set(true)))
        .child(Button::new("hide_parent").on_click(move || around.set(true)))
        .child(Button::new("remove").on_click(move || there.set(false)))
        .child(Button::new("back").on_click(move || {
            enabled.set(true);
            hidden.set(false);
            around.set(false);
            there.set(true);
        }))
        .child(Column::new().hidden(around).child(Dyn::new(move || {
            if there.get() {
                DatePicker::new(date)
                    .enabled(enabled)
                    .hidden(hidden)
                    .on_change(|d| log(format!("date {d:?}")))
                    .into()
            } else {
                Text::new("gone").into()
            }
        })))
        .child(
            Button::new("Cancel")
                .role(ButtonRole::Cancel)
                .on_click(|| log("cancel")),
        )
        .child(
            Button::new("OK")
                .role(ButtonRole::Default)
                .on_click(|| log("ok")),
        )
        .into()
}

pub(super) fn run() {
    let case = std::env::var("CALENDAR_CASE").unwrap_or_else(|_| "escape".into());
    take_log();
    let mut driver = driver(App::new().window(Window::new("Pickers", view).size(460.0, 420.0)));
    let app = NSApplication::sharedApplication(mtm());
    let host = driver.window(WINDOW).unwrap();
    let field = date_picker(&driver);
    // Compare the same event path and window with an ordinary AppKit
    // control at the same position, with no Aluminium subclass or target.
    let field = if case.starts_with("plain_") {
        let plain = NSDatePicker::new(mtm());
        plain.setDatePickerStyle(field.datePickerStyle());
        plain.setDatePickerElements(field.datePickerElements());
        plain.setPresentsCalendarOverlay(true);
        plain.setCalendar(field.calendar().as_deref());
        plain.setTimeZone(field.timeZone().as_deref());
        plain.setDateValue(&field.dateValue());
        plain.setFrame(field.frame());
        field.setHidden(true);
        // SAFETY: the field is in the live window.
        unsafe { field.superview() }.unwrap().addSubview(&plain);
        plain
    } else {
        field
    };
    let input = driver.view(only(&driver, WidgetKind::TextInput)).unwrap();
    let content = host.contentView().unwrap();
    activate(&mut driver, &field);
    let screen = NSScreen::mainScreen(mtm()).unwrap();
    println!(
        "PROBE {case} screen={:?} visible={:?} host={:?} field={:?} input={:?}",
        screen.frame(),
        screen.visibleFrame(),
        host.frame(),
        host.convertRectToScreen(field.convertRect_toView(field.bounds(), None)),
        host.convertRectToScreen(input.convertRect_toView(input.bounds(), None))
    );
    click(&mut driver, &field, 12.0, 12.0);
    state("opened", &driver, &field);
    println!(
        "PROBE {case} panel frame={:?}",
        calendar().expect("calendar after click").frame()
    );

    let operation = case.strip_prefix("plain_").unwrap_or(&case);
    match operation {
        "escape" | "return" => post(&host, operation == "return"),
        "escape_key_window" | "return_key_window" => {
            post(
                &app.keyWindow().expect("key window at open"),
                case.starts_with("return"),
            );
        }
        "click_elsewhere" => click(&mut driver, &input, 12.0, 12.0),
        "click_background" => click(&mut driver, &content, 435.0, 30.0),
        "disable" | "hide" | "hide_parent" | "remove" => button(&mut driver, &case),
        "native_disable" => field.setEnabled(false),
        "focus_none" => println!(
            "PROBE focus_none accepted={}",
            host.makeFirstResponder(None)
        ),
        "focus_content" => println!(
            "PROBE focus_content accepted={}",
            host.makeFirstResponder(Some(&content))
        ),
        "focus_input" => println!(
            "PROBE focus_input accepted={}",
            host.makeFirstResponder(Some(&input))
        ),
        "rekey" => host.makeKeyWindow(),
        "panel_focus_none" => println!(
            "PROBE panel_focus_none accepted={}",
            calendar().unwrap().makeFirstResponder(None)
        ),
        "abort_editing" => println!("PROBE abort_editing accepted={}", field.abortEditing()),
        "hide_turn" => {
            field.setHidden(true);
            state("hidden", &driver, &field);
            driver.run_for(SETTLE);
            state("still hidden", &driver, &field);
            field.setHidden(false);
        }
        "detach_turn" | "detach_now" => {
            // SAFETY: the parent stays in the live window throughout.
            let parent = unsafe { field.superview() }.unwrap();
            field.removeFromSuperview();
            if case == "detach_turn" {
                state("detached", &driver, &field);
                driver.run_for(SETTLE);
                state("still detached", &driver, &field);
            }
            parent.addSubview(&field);
        }
        "overlay_off" => field.setPresentsCalendarOverlay(false),
        "cancel_responder" | "cancel_panel" | "cancel_field" => {
            let target = match case.as_str() {
                "cancel_responder" => host.firstResponder().unwrap(),
                "cancel_panel" => calendar().unwrap().into_super(),
                _ => field.clone().into_super().into_super().into_super(),
            };
            // SAFETY: cancelOperation: takes a single nullable object argument.
            let sent = unsafe { target.tryToPerform_with(objc2::sel!(cancelOperation:), None) };
            println!("PROBE {case} sent={sent}");
        }
        "escape_panel" => post(&calendar().unwrap(), false),
        "send_escape" | "send_escape_panel" | "escape_disable" => {
            let panel = calendar().unwrap();
            for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
                if case != "send_escape_panel" {
                    app.sendEvent(&key_event(&host, kind, 53, "\u{1b}"));
                } else {
                    panel.sendEvent(&key_event(&panel, kind, 53, "\u{1b}"));
                }
            }
            if case == "escape_disable" {
                state("sent Escape", &driver, &field);
                host.makeFirstResponder(None);
                field.setEnabled(false);
            }
        }
        "order_disable" => {
            calendar().unwrap().orderOut(None);
            host.makeFirstResponder(None);
            field.setEnabled(false);
        }
        "disable_escape" => {
            button(&mut driver, "disable");
            state("disabled", &driver, &field);
            if let Some(panel) = calendar() {
                post(&panel, false);
            }
        }
        "order_out" | "detach_order_out" => {
            let panel = calendar().unwrap();
            if case == "detach_order_out" {
                if let Some(parent) = panel.parentWindow() {
                    parent.removeChildWindow(&panel);
                }
            }
            panel.orderOut(None);
        }
        "close" => {
            let panel = calendar().unwrap();
            if panel.isReleasedWhenClosed() {
                println!("PROBE close turning off release on close");
                // SAFETY: keep the outstanding Retained valid across close.
                unsafe { panel.setReleasedWhenClosed(false) };
            }
            panel.close();
        }
        _ => panic!("unknown case {case}"),
    }
    state("after action", &driver, &field);
    driver.run_for(SETTLE);
    state("settled", &driver, &field);
    if matches!(
        operation,
        "escape" | "return" | "escape_key_window" | "return_key_window"
    ) {
        let target = if case.ends_with("_key_window") {
            app.keyWindow()
        } else {
            Some(host.clone())
        };
        if let Some(window) = target {
            post(&window, operation.starts_with("return"));
            driver.run_for(SETTLE);
            state("second key", &driver, &field);
        } else {
            println!("PROBE {case} no key window for second key");
        }
    }
    driver.run_for(Duration::from_secs(1));
    state("one second later", &driver, &field);
    println!("PROBE {case} model kept={}", a_date(&driver, "2024-10-16"));

    if calendar().is_none() {
        match case.as_str() {
            "disable" | "disable_escape" | "hide" | "hide_parent" | "remove" => {
                button(&mut driver, "back")
            }
            "native_disable" | "escape_disable" | "order_disable" => field.setEnabled(true),
            "overlay_off" => field.setPresentsCalendarOverlay(true),
            _ => {}
        }
        driver.run_for(SETTLE);
        let current = if case == "remove" {
            date_picker(&driver)
        } else {
            field.clone()
        };
        activate(&mut driver, &current);
        click(&mut driver, &current, 12.0, 12.0);
        state("clicked again", &driver, &current);
        if calendar().is_none() {
            host.makeFirstResponder(None);
            driver.run_for(SETTLE);
            click(&mut driver, &current, 12.0, 12.0);
            state("retry after clearing focus", &driver, &current);
        }
    }
    if calendar().is_some() {
        post_key(&mut driver, Key::Escape);
        state("cleanup Escape", &driver, &field);
    }
    if let Some(panel) = calendar() {
        panel.orderOut(None);
    }
}
