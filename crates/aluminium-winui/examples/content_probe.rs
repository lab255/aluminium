//! The WinUI content in the windows of the Win32 shell, used as a person and
//! a screen reader use it: `content_probe <case>` prints a `RESULT` line for
//! each thing it looks at and ends with 1 if one is `WRONG`. For a test
//! machine: it moves the pointer and types.

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
#[path = "support/desk.rs"]
mod desk;

#[cfg(target_os = "windows")]
#[path = "support/compose_text.rs"]
mod compose_text;

#[cfg(target_os = "windows")]
fn main() {
    probe::main();
}

#[cfg(target_os = "windows")]
#[path = "support"]
mod probe {
    mod after_cases;
    mod area_cases;
    mod assist_cases;
    mod calendar_cases;
    mod cell_cases;
    mod chrome_cases;
    mod composed_cases;
    mod driver_cases;
    mod ends_cases;
    mod field_cases;
    mod font_cases;
    mod going_cases;
    mod hover_cases;
    mod kept_cases;
    mod kinds_cases;
    mod late_cases;
    mod log_cases;
    mod menu_cases;
    mod modal_cases;
    mod press_cases;
    mod read_cases;
    mod review_cases;
    #[path = "../../../aluminium-core/tests/common/ring_pages.rs"]
    mod ring_pages;
    #[path = "../../../aluminium-core/tests/common/ring_rule.rs"]
    mod ring_rule;
    mod ring_rule_cases;
    mod scroll_cases;
    mod select_cases;
    mod state_cases;
    mod surface_cases;
    mod table_assist_cases;
    mod table_cases;
    mod table_cell_cases;
    mod table_header_cases;
    mod table_input_cases;
    mod text_cases;
    mod tree_cases;
    mod web_cases;
    mod wheel_cases;

    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use aluminium::prelude::*;
    use aluminium::protocol::{AlertButton, AlertOptions, ButtonRole, Figures, Prop, WindowId};
    use aluminium_core::backend::Backend;
    use aluminium_core::tree::{NodeId, NodeKind, Op, WindowOptions};
    use aluminium_core::{AluError, UiCore};
    use aluminium_winui::xaml::host::Runtime;
    use aluminium_winui::xaml::lost_for_others;
    use aluminium_winui::WinUiBackend;
    use windows::core::{Interface, BOOL};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::UI::Accessibility::{
        IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, UIA_InvokePatternId,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_K, VK_N, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible, PostMessageW, SendMessageTimeoutW, SMTO_NORMAL, WM_CLOSE, WM_NULL,
    };

    use super::desk;

    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// The driver asks the app to hide "vanish" (1) or disable "disable" (2),
    /// as nothing it can press does from behind another window: UI Automation
    /// brings it to the front.
    static BEHIND: AtomicU32 = AtomicU32::new(0);
    /// Which rows there are, for `rows`.
    static TURN: AtomicU32 = AtomicU32::new(0);
    static WRONG: AtomicU32 = AtomicU32::new(0);

    fn say(what: impl std::fmt::Display) {
        println!("APP {what}");
        SAID.lock().unwrap().push(what.to_string());
    }

    fn check(what: &str, ok: bool, saw: impl std::fmt::Debug) {
        println!("RESULT {what}: {} {saw:?}", if ok { "ok" } else { "WRONG" });
        if !ok {
            WRONG.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub fn main() {
        let case = std::env::args().nth(1).unwrap_or_default();
        // No case of its own: the other process of `surface-told`.
        if case == "listen" {
            return state_cases::listen();
        }
        // Nor this one: that of `table-assist-far`.
        if case == "far" {
            return table_assist_cases::far_away();
        }
        // Nor this one: that of the web views.
        if case == "tree" {
            let window: isize = std::env::args().nth(2).unwrap().parse().unwrap();
            let _ = desk::print_tree(HWND(window as *mut c_void), &[]);
            std::process::exit(0);
        }
        match case.as_str() {
            "first" => first(),
            "rows" => rows(),
            "looks" => looks(),
            "twice" => twice(),
            "refused" => refused(),
            "panic" => panics(),
            "nothing" => ends_cases::nothing_to_focus(),
            "behind" => ends_cases::behind_a_dialog(),
            "handles" => ends_cases::two_handles(),
            "kept" => ends_cases::kept_core(),
            "late" => late_cases::late(),
            "kinds" => kinds_cases::kinds(),
            "drop" => kinds_cases::drop_down(),
            "open" => kinds_cases::open_list(),
            "open-gone" => kinds_cases::open_gone(),
            "rows-change" => kinds_cases::rows_change(),
            "rows-keys" => kinds_cases::rows_change_by_keys(),
            "rows-stay" => kinds_cases::rows_stay(),
            "close-open" => kinds_cases::close_open(),
            "scroll" => scroll_cases::scroll(),
            "scroll-start" => scroll_cases::at_start(),
            "scroll-focus" => scroll_cases::focus(),
            "scroll-field" => scroll_cases::field(),
            "scroll-field-wide" => scroll_cases::wide_field(),
            "text" => text_cases::text(),
            "text-given-back" => text_cases::given_back(),
            "text-compose" => text_cases::composed(),
            "secure" => field_cases::secure(),
            "secure-refused" => field_cases::refused(),
            "number" => field_cases::number(),
            "number-drafts" => field_cases::number_drafts(),
            "number-dialog" => field_cases::number_dialog(),
            "number-steps" => field_cases::steps(),
            "composed" => composed_cases::composed(),
            "calendar" => calendar_cases::choose(),
            "calendar-limits" => calendar_cases::limits(),
            "calendar-dialog" => calendar_cases::dialog(),
            "calendar-writes" => calendar_cases::writes(),
            "calendar-told" => calendar_cases::told(),
            "calendar-point" => calendar_cases::point(),
            "calendar-ends" => calendar_cases::ends(),
            "calendar-more" => calendar_cases::others(),
            "calendar-looks" => calendar_cases::looks(),
            "chrome" => chrome_cases::chrome(),
            "hover-still" => hover_cases::at_rest(),
            "hover-covers" => hover_cases::covered(),
            "hover-scroll" => hover_cases::scrolled(),
            "hover-press" => hover_cases::pressed(),
            "hover-window" => hover_cases::in_windows(),
            "hover-tip" => hover_cases::with_tip(),
            "hover-modal" => hover_cases::behind_modal(),
            "backdrop" => chrome_cases::backdrop(),
            "image-role" => chrome_cases::image_role(),
            "fonts" => font_cases::fonts(),
            "kinds-fonts" => font_cases::of_kinds(),
            "kinds-fonts-shown" => font_cases::of_kinds_shown(),
            "fields-asked" => field_cases::asked(),
            "fields-kept" => field_cases::kept(),
            "fields-windows" => field_cases::windows(),
            "area-text" => area_cases::text(),
            "area-keys" => area_cases::keys(),
            "area-tab" => area_cases::tab(),
            "area-tab-dialog" => area_cases::tab_in_dialog(),
            "area-tab-sheet" => area_cases::tab_in_sheet(),
            "area-tab-popover" => area_cases::tab_in_popover(),
            "area-tab-above" => area_cases::tab_in_popover_of_dialog(),
            "area-writes" => area_cases::writes(),
            "area-dialog" => area_cases::dialog(),
            "area-kept" => area_cases::kept(),
            "area-scroll" => area_cases::scroll(),
            "area-looks" => area_cases::looks(),
            "log" => log_cases::log(),
            "log-wrap" => log_cases::wrap(),
            "log-sideways" => log_cases::sideways(),
            "log-wide" => log_cases::wide(),
            "log-select" => select_cases::select(),
            "log-select-keys" => select_cases::keys(),
            "log-dialog" => select_cases::dialog(),
            "log-read" => read_cases::read(),
            "log-read-wide" => read_cases::wide(),
            "log-million" => log_cases::million(),
            "cells" => cell_cases::cells(),
            "cells-keys" => cell_cases::keys(),
            "cells-compose" => cell_cases::compose(),
            "cells-read" => cell_cases::read(),
            "cells-dialog" => cell_cases::dialog(),
            "cells-edit" => cell_cases::edits(),
            "cells-flood" => cell_cases::flood(),
            "web" => web_cases::web_view(),
            "web-ask" => web_cases::asks(),
            "web-fails" => web_cases::fails(),
            "web-place" => web_cases::place(),
            "web-keys" => web_cases::keys(),
            "web-keys-page" => web_cases::keys_page(),
            "web-close" => web_cases::closes_app_first(),
            "web-close-page" => web_cases::closes_page_first(),
            "web-f6" => web_cases::f6(),
            "web-f6-alone" => web_cases::f6_alone(),
            "web-f6-dialog" => web_cases::f6_dialog(),
            "web-edit" => web_cases::edits(),
            "kept-actions" => kept_cases::actions(),
            "kept-clear" => kept_cases::clear(),
            "kinds-looks" => kinds_cases::looks_of_kinds(),
            "slider-grid" => review_cases::slider_grid(),
            "slider-tie" => review_cases::slider_tie(),
            "slider-outside" => review_cases::slider_outside(),
            "slider-held" => review_cases::slider_held(),
            "slider-range" => review_cases::slider_range(),
            "slider-queue" => review_cases::slider_queue(),
            "image-gone" => review_cases::image_gone(),
            "label-copy" => review_cases::label_copy(),
            "label-middle" => review_cases::label_middle(),
            "surface" => surface_cases::pointer(),
            "surface-value" => press_cases::value(),
            "surface-stays" => press_cases::stays(),
            "surface-up" => press_cases::up(),
            "surface-clip" => press_cases::clip(),
            "surface-touch" => press_cases::touch(),
            "surface-late" => press_cases::late(),
            "surface-ends" => surface_cases::ends(),
            "surface-off" => surface_cases::disabled(),
            "surface-keys" => surface_cases::keys(),
            "surface-ring" => surface_cases::ring(),
            "ring-sidebar" => ring_rule_cases::rows(true),
            "ring-list" => ring_rule_cases::rows(false),
            "ring-said" => ring_rule_cases::said(),
            "ring-page" => ring_rule_cases::page(),
            "ring-close" => ring_rule_cases::close(),
            "ring-held" => ring_rule_cases::held(),
            "ring-held-page" => ring_rule_cases::held_page(),
            "menu-list" => ring_rule_cases::menu_key(),
            "surface-states" => state_cases::states(),
            "surface-pickers" => state_cases::picking(),
            "surface-told" => state_cases::told(),
            "kinds-says" => state_cases::of_kinds(),
            "surface-split" => state_cases::split(),
            "surface-scroll" => state_cases::in_scroll(),
            "surface-through" => surface_cases::through(),
            "surface-fade" => surface_cases::fade(),
            "surface-gone" => surface_cases::gone(),
            "surface-looks" => surface_cases::looks(),
            "shape-looks" => surface_cases::shapes(),
            "surface-tree" => surface_cases::tree(),
            "table" => table_cases::table_case(),
            "table-heights" => table_cases::heights(),
            "table-list" => table_cases::list_case(),
            "table-fling" => table_cases::fling(),
            "table-looks" => table_cases::looks(),
            "table-press" => table_input_cases::press(),
            "table-press-plain" => table_input_cases::press_plain(),
            "table-busy" => table_input_cases::busy(),
            "table-busy-plain" => table_input_cases::busy_plain(),
            "table-keys" => table_input_cases::keys(),
            "table-keys-plain" => table_input_cases::keys_plain(),
            "table-menu" => table_input_cases::menu(),
            "table-menu-plain" => table_input_cases::menu_plain(),
            "table-touch" => table_input_cases::touch(),
            "table-through" => table_input_cases::through(),
            "table-rings" => table_input_cases::rings(),
            "table-header" => table_header_cases::header(),
            "table-header-plain" => table_header_cases::header_plain(),
            "table-header-more" => table_header_cases::more(),
            "table-header-keys" => table_header_cases::keys(),
            "table-sideways" => table_header_cases::sideways(),
            "table-header-looks" => table_header_cases::looks(),
            "table-cells" => table_cell_cases::cells(),
            "table-cells-plain" => table_cell_cases::cells_plain(),
            "table-cells-touch" => table_cell_cases::touch(),
            "table-cells-tab" => table_cell_cases::tab(),
            "table-cells-show" => table_cell_cases::shows(),
            "table-cells-kept" => table_cell_cases::kept(),
            "table-cells-kept-plain" => table_cell_cases::kept_plain(),
            "table-cells-slider" => table_cell_cases::slider(),
            "table-cells-looks" => table_cell_cases::looks(),
            "table-assist" => table_assist_cases::assist(),
            "table-assist-plain" => table_assist_cases::assist_plain(),
            "table-assist-cells" => table_assist_cases::assist_cells(),
            "table-assist-far" => table_assist_cases::assist_far(),
            "table-assist-press" => table_assist_cases::assist_press(),
            "table-assist-press-plain" => table_assist_cases::assist_press_plain(),
            "table-assist-asks" => table_assist_cases::assist_asks(),
            "table-assist-list" => table_assist_cases::assist_list(),
            "table-assist-list-plain" => table_assist_cases::assist_list_plain(),
            "driver" => driver_cases::driver(),
            "modal" => modal_cases::modal(),
            "after-dialog" => after_cases::after_dialog(),
            "going-buttons" => going_cases::of_buttons(),
            "going-page" => going_cases::of_page(),
            "going-hidden" => going_cases::of_hidden(),
            "going-table" => going_cases::of_table(),
            "going-scrolled" => going_cases::of_scrolled(),
            "rows-asked" => assist_cases::asked(),
            "at-point" => tree_cases::kinds_tree(),
            "tree-ends" => tree_cases::ends(),
            "at-point-plain" => tree_cases::kinds_tree_plain(),
            "web-tree" => tree_cases::tree(),
            "web-tree-plain" => tree_cases::tree_plain(),
            "menu-wheel" => wheel_cases::wheel(),
            "split-wheel" => wheel_cases::beside_a_divider(),
            "menu-outside" => menu_cases::outside(),
            "menu-asked" => menu_cases::asked_in_content(),
            "menu-asked-plain" => menu_cases::asked_plain(),
            "menu-keys" => menu_cases::keys(),
            "menu-keys-plain" => menu_cases::keys_plain(),
            "menu-outside-plain" => menu_cases::outside_plain(),
            _ => {
                panic!("no such case: {case:?}")
            }
        }
        let wrong = WRONG.load(Ordering::SeqCst);
        println!("RESULT total: {wrong} wrong");
        std::process::exit(i32::from(wrong > 0));
    }

    /// Run `app`, with `drive` on a thread of its own; it closes the windows.
    fn run(app: App, backend: WinUiBackend, drive: fn(&Driver)) -> Result<(), String> {
        run_by(app, backend.in_shell(), drive)
    }

    fn run_by(app: App, backend: impl Backend, drive: fn(&Driver)) -> Result<(), String> {
        let driver = std::thread::spawn(move || {
            let window = Driver::find("Content");
            desk::keys_to(window.hwnd);
            // A driver that gives up must not leave the app standing.
            struct Close(isize);
            impl Drop for Close {
                fn drop(&mut self) {
                    // SAFETY: a plain message.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(self.0 as *mut c_void)),
                            WM_CLOSE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            let _close = Close(window.hwnd.0 as isize);
            drive(&window);
        });
        let done = app.run_with(backend);
        let drove = driver.join().is_ok();
        check("the driver came to its end", drove, ());
        let lost = lost_for_others();
        check("nothing for other programs failed", lost == 0, lost);
        done.map_err(|error| error.to_string())
    }

    fn button(name: &'static str) -> Button {
        Button::new(name)
            .control_style(ControlStyle::Native)
            .test_id(name)
            .on_focus(move |on| say(format!("focus {name} {on}")))
    }

    /// One that only says it was clicked.
    fn plain(name: &'static str) -> Button {
        button(name).on_click(move || say(format!("clicked {name}")))
    }

    fn controls() -> View {
        let clicks = signal(0);
        let gone = signal(false);
        let off = signal(false);
        interval(50, move || {
            let what = BEHIND.swap(0, Ordering::SeqCst);
            match what {
                0 => return,
                1 => gone.set(true),
                _ => off.set(true),
            }
            say(format!("did {what}"));
        })
        .detach();
        let wanted = FocusHandle::new();
        // Before there is a window: it waits until the button is loaded.
        wanted.focus();
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(Text::dynamic(move || format!("{} clicks", clicks.get())).test_id("count"))
            .child(plain("one").tooltip("The first"))
            .child(button("two").focus_handle(&wanted).on_click(move || {
                say("clicked two");
                clicks.set(clicks.get() + 1);
            }))
            .child(plain("off").enabled(false))
            .child(plain("keyed").shortcut(Shortcut::primary('k')))
            .child(
                button("vanish")
                    .hidden(move || gone.get())
                    .on_click(move || {
                        say("clicked vanish");
                        gone.set(true);
                    }),
            )
            .child(
                button("disable")
                    .enabled(move || !off.get())
                    .on_click(move || {
                        say("clicked disable");
                        off.set(true);
                    }),
            )
            .child(button("back").on_click(move || {
                say("clicked back");
                gone.set(false);
                off.set(false);
                wanted.focus();
            }))
            .child(button("ask").on_click(|| {
                say("clicked ask");
                let options = AlertOptions::new("Sure?")
                    .button(AlertButton::new("No").role(ButtonRole::Cancel))
                    .button(AlertButton::new("Yes").role(ButtonRole::Default));
                show_alert(options, |which| say(format!("answered {which:?}")));
            }))
            .child(plain("OK").role(ButtonRole::Default))
            .child(plain("Cancel").role(ButtonRole::Cancel))
            .into()
    }

    fn app(ui: fn() -> View) -> App {
        App::new()
            .menu_bar(|| {
                MenuBar::new().menu(Menu::new("File").item(
                    MenuItem::new("New", || say("menu New")).shortcut(Shortcut::primary('n')),
                ))
            })
            .window(Window::new("Content", ui).size(420.0, 560.0))
    }

    fn first() {
        let done = run(app(controls), WinUiBackend::new(), |d| {
            d.told("the focus waits for the button", 0, &["focus two true"]);
            d.are_in_place();
            // The pointer, and what the app shows for it.
            let at = d.mark();
            d.click("one");
            let moved = ["focus two false", "focus one true", "clicked one"];
            d.told("a click", at, &moved);
            let at = d.mark();
            d.click("two");
            d.told(
                "another",
                at,
                &["focus one false", "focus two true", "clicked two"],
            );
            d.until("the label follows", || d.name("count") == "1 clicks");
            let at = d.mark();
            d.click("off");
            d.told("a disabled one", at, &[]);
            let r = d.rect("two");
            desk::click(POINT {
                x: r.left + 40,
                y: r.bottom + 4,
            });
            d.told("between two", at, &[]);

            // Tab, around both ends and past the disabled one.
            let at = d.mark();
            d.key(VK_TAB);
            d.told("Tab", at, &["focus two false", "focus keyed true"]);
            let at = d.mark();
            for _ in 0..6 {
                d.key(VK_TAB);
                d.settle();
            }
            d.key(VK_TAB);
            let last = ["focus Cancel false", "focus one true"];
            d.ends("Tab from the last to the first", at, &last);
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            let back = ["focus one false", "focus Cancel true"];
            d.told("Shift+Tab from the first to the last", at, &back);

            // Keys: the control's own, then the window's.
            let at = d.mark();
            d.key(VK_SPACE);
            d.told("Space", at, &["clicked Cancel"]);
            let at = d.mark();
            d.key(VK_RETURN);
            d.told("Return is the focused button's", at, &["clicked Cancel"]);
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            d.key(VK_ESCAPE);
            let escaped = ["focus Cancel false", "focus OK true", "clicked Cancel"];
            d.told("Escape", at, &escaped);
            let at = d.mark();
            d.key_with(VK_K, VK_CONTROL);
            d.told("a key equivalent", at, &["clicked keyed"]);
            let at = d.mark();
            d.key_with(VK_N, VK_CONTROL);
            d.told("a menu's shortcut", at, &["menu New"]);

            // What had the focus goes: nothing has it, and Tab starts over.
            let at = d.mark();
            d.click("vanish");
            let gone = [
                "focus OK false",
                "focus vanish true",
                "clicked vanish",
                "focus vanish false",
            ];
            d.told("the button hides itself", at, &gone);
            let at = d.mark();
            d.key(VK_RETURN);
            d.told("Return with the focus on nothing", at, &["clicked OK"]);
            let at = d.mark();
            d.key(VK_TAB);
            d.told("Tab from nothing", at, &["focus one true"]);
            let at = d.mark();
            d.click("disable");
            let gone = [
                "focus one false",
                "focus disable true",
                "clicked disable",
                "focus disable false",
            ];
            d.told("the button disables itself", at, &gone);
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            d.told("Shift+Tab from nothing", at, &["focus Cancel true"]);
            let at = d.mark();
            d.click("back");
            let back = [
                "focus Cancel false",
                "focus back true",
                "clicked back",
                "focus back false",
                "focus two true",
            ];
            d.told("the app moves the focus", at, &back);

            // Another program: UI Automation.
            let at = d.mark();
            d.invoke("one");
            d.ends("a press by UI Automation", at, &["clicked one"]);
            let at = d.mark();
            d.focus("keyed");
            d.ends("the focus by UI Automation", at, &["focus keyed true"]);

            // A dialog of the shell's, and the focus after it.
            let at = d.mark();
            d.click("ask");
            d.ends("it asks", at, &["clicked ask"]);
            d.settle();
            let at = d.mark();
            d.key(VK_RETURN);
            d.until("the answer", || {
                d.since(at).iter().any(|s| s.starts_with("answered"))
            });
            d.until("the focus after the dialog", || d.focused() == "ask");
            let at = d.mark();
            d.key(VK_SPACE);
            d.ends("and the keys", at, &["clicked ask"]);
            d.settle();
            d.key(VK_ESCAPE);
            d.until("answered again", || {
                d.since(at).iter().any(|s| s.starts_with("answered"))
            });

            // To another window and back: the desktop, then the title bar.
            d.focus("one");
            let at = d.mark();
            d.leave();
            d.come_back();
            d.until("the focus after another window", || d.focused() == "one");
            d.key(VK_SPACE);
            d.ends("and the keys then", at, &["clicked one"]);
            // Its control hides meanwhile: nothing has the focus then.
            for (what, name) in [(1, "vanish"), (2, "disable")] {
                d.focus(name);
                let at = d.mark();
                d.leave();
                BEHIND.store(what, Ordering::SeqCst);
                let did = format!("did {what}");
                d.until("it goes behind", || d.since(at).contains(&did));
                check("still behind", !d.foreground(), ());
                d.come_back();
                let at = d.mark();
                d.key(VK_RETURN);
                d.told("nothing has the focus", at, &["clicked OK"]);
            }
            let at = d.mark();
            d.key(VK_TAB);
            d.told("Tab starts over", at, &["focus one true"]);
            d.print();
        });
        check("the app ends well", done.is_ok(), done);
    }

    /// Rows that move, come and go, by keys of the menu's, which leave the
    /// focus where it is.
    fn keyed_rows() -> View {
        let turn = signal(0);
        interval(20, move || {
            let to = TURN.load(Ordering::SeqCst);
            if turn.get_untracked() != to {
                turn.set(to);
                say(format!("turn {to}"));
            }
        })
        .detach();
        let now = move || match turn.get() {
            0 => vec!["a", "b", "c"],
            1 => vec!["c", "a", "b"],
            2 => vec!["c", "new", "b", "a"],
            3 => vec!["new", "a"],
            _ => vec!["new"],
        };
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(list_keyed(now, |name| *name, |_, name| plain(name).into()))
            .child(plain("last"))
            .into()
    }

    fn rows() {
        let window = Window::new("Content", keyed_rows).size(320.0, 420.0);
        let done = run(App::new().window(window), WinUiBackend::new(), |d| {
            let orders: [&[&str]; 4] = [
                &["a", "b", "c", "last"],
                &["c", "a", "b", "last"],
                &["c", "new", "b", "a", "last"],
                &["new", "a", "last"],
            ];
            d.are_read("at first", orders[0]);
            d.click("b");
            for (turn, order) in orders.iter().enumerate().skip(1) {
                let at = d.mark();
                TURN.store(turn as u32, Ordering::SeqCst);
                let said = format!("turn {turn}");
                // Nothing about the focus: it stays as rows move, and a row
                // that went with it has no handler left to tell.
                d.told("the rows change", at, &[said.as_str()]);
                d.are_read(&said, order);
            }
            let at = d.mark();
            d.key(VK_TAB);
            d.key(VK_TAB);
            let tabs = ["focus new true", "focus new false", "focus a true"];
            d.told("Tab goes by the new order", at, &tabs);
            // The row with the focus goes while another window is in front.
            let at = d.mark();
            d.leave();
            TURN.store(4, Ordering::SeqCst);
            d.until("a row goes behind", || {
                d.since(at).iter().any(|s| s == "turn 4")
            });
            check("still behind", !d.foreground(), ());
            d.come_back();
            let at = d.mark();
            d.key(VK_TAB);
            d.told("Tab starts over", at, &["focus new true"]);
        });
        check("the app ends well", done.is_ok(), done);
    }

    fn styles() -> View {
        let styled = |name, style| plain(name).button_style(style);
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(Text::new("A label").test_id("label"))
            .child(Text::new("Bold").bold().test_id("bold"))
            .child(styled("Bordered", ButtonStyle::Bordered))
            .child(styled("Prominent", ButtonStyle::Prominent))
            .child(styled("Plain", ButtonStyle::Plain))
            .child(styled("Link", ButtonStyle::Link))
            .child(styled("Disabled", ButtonStyle::Prominent).enabled(false))
            .child(plain("Default").role(ButtonRole::Default))
            .into()
    }

    fn looks() {
        for dark in [false, true] {
            let look = match dark {
                true => WindowAppearance::Dark,
                false => WindowAppearance::Light,
            };
            let window = Window::new("Content", styles)
                .size(320.0, 420.0)
                .appearance(look);
            let backend = WinUiBackend::new().keep_runtime();
            let drive = match dark {
                true => |d: &Driver| d.look("dark"),
                false => |d: &Driver| d.look("light"),
            };
            let done = run(App::new().window(window), backend, drive);
            check("the app ends well", done.is_ok(), done);
        }
        let ended = Runtime::end();
        check("WinUI ends", ended.is_ok(), ended);
    }

    /// Two sessions in one process, the second as good as the first, and
    /// WinUI ends once, after both.
    fn twice() {
        for turn in ["first", "second"] {
            let done = run(app(controls), WinUiBackend::new().keep_runtime(), |d| {
                d.until("it has the focus", || d.focused() == "two");
                let at = d.mark();
                d.click("one");
                d.ends("a click", at, &["clicked one"]);
                d.key(VK_TAB);
                d.until("Tab", || d.focused() == "two");
            });
            check(&format!("the {turn} session"), done.is_ok(), done);
        }
        let ended = Runtime::end();
        check("WinUI ends", ended.is_ok(), ended);
    }

    /// An app that sends its tree itself can ask for what no `Text` has, whatever
    /// this backend can do by then.
    struct Nonsense(WinUiBackend);

    impl Backend for Nonsense {
        fn run(self, core: UiCore) -> Result<(), AluError> {
            let id = NodeId(1);
            let asked = core.apply_ops(&[
                Op::CreateNode {
                    id,
                    kind: NodeKind::Label,
                },
                Op::SetProp {
                    id,
                    prop: Prop::Placeholder("none".into()),
                },
                Op::OpenWindow {
                    window: WindowId(1),
                    options: WindowOptions::new("Refused"),
                    root: id,
                },
            ]);
            check("it can be asked for", asked.is_ok(), asked);
            self.0.run(core)
        }
    }

    fn refused() {
        let done = App::new()
            .run_with(Nonsense(WinUiBackend::new().in_shell()))
            .map_err(|error| error.to_string());
        let named = matches!(&done, Err(error) if error.contains("Placeholder"));
        check("what is not there is named", named, done);
    }

    fn panics() {
        let ui = || {
            Column::new()
                .child(button("one").on_click(|| panic!("asked for")))
                .into()
        };
        // The app's code runs from the shell's loop, not inside XAML: its panic
        // is the session's error, as with the controls of Windows.
        let done = run(
            App::new().window(Window::new("Content", ui)),
            WinUiBackend::new(),
            |d| {
                d.click("one");
                d.until("the window goes", || window("Content").is_none());
            },
        );
        let named = matches!(&done, Err(error) if error.contains("asked for"));
        check("the app's panic is the session's error", named, done);
    }

    struct Driver {
        hwnd: HWND,
        automation: IUIAutomation,
        root: IUIAutomationElement,
    }

    const WAIT: Duration = Duration::from_secs(10);

    fn wait(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + WAIT;
        while !done() {
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// This process's shown window called `title`.
    fn window(title: &str) -> Option<HWND> {
        struct Search(String, Option<HWND>);
        unsafe extern "system" fn each(hwnd: HWND, search: LPARAM) -> BOOL {
            // SAFETY: the `Search` of the call below; plain queries.
            unsafe {
                let search = &mut *(search.0 as *mut Search);
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let mut name = [0; 64];
                let length = GetWindowTextW(hwnd, &mut name) as usize;
                let same = String::from_utf16_lossy(&name[..length]) == search.0;
                if same && pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
                    search.1 = Some(hwnd);
                }
            }
            BOOL(1)
        }
        let mut search = Search(title.into(), None);
        // SAFETY: `search` outlives the call.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize));
        }
        search.1
    }

    impl Driver {
        fn find(title: &str) -> Driver {
            assert!(wait(|| window(title).is_some()), "no window");
            let hwnd = window(title).unwrap();
            let automation = desk::automation().unwrap();
            // A window that has only just come may not answer yet.
            let mut root = None;
            wait(|| {
                // SAFETY: a UI Automation client on a thread of its own.
                let asked = unsafe { automation.ElementFromHandle(hwnd) };
                if let Err(why) = &asked {
                    println!("NOT YET {why}");
                }
                root = asked.ok();
                root.is_some()
            });
            let root = root.expect("the window's element");
            let driver = Driver {
                hwnd,
                automation,
                root,
            };
            driver.settle();
            driver
        }

        fn mark(&self) -> usize {
            self.settle();
            SAID.lock().unwrap().len()
        }

        fn since(&self, at: usize) -> Vec<String> {
            SAID.lock().unwrap()[at..].to_vec()
        }

        /// Until the app has nothing more to do: it answered twice, and has
        /// said nothing for some of its turns.
        fn settle(&self) {
            let mut quiet = 0;
            let mut said = usize::MAX;
            while quiet < 10 {
                // SAFETY: a message without a meaning.
                unsafe {
                    let (w, l) = (WPARAM(0), LPARAM(0));
                    SendMessageTimeoutW(self.hwnd, WM_NULL, w, l, SMTO_NORMAL, 5000, None);
                }
                let now = SAID.lock().unwrap().len();
                quiet = if now == said { quiet + 1 } else { 0 };
                said = now;
                std::thread::sleep(Duration::from_millis(15));
            }
        }

        /// The app says exactly `lines` after `at`.
        fn told(&self, what: &str, at: usize, lines: &[&str]) {
            wait(|| self.since(at).len() >= lines.len());
            self.settle();
            let said = self.since(at);
            check(what, said == lines, said);
        }

        /// What the app says after `at` ends with `lines`.
        fn ends(&self, what: &str, at: usize, lines: &[&str]) {
            let done = wait(|| {
                let said = self.since(at);
                said.len() >= lines.len() && said[said.len() - lines.len()..] == *lines
            });
            check(what, done, self.since(at));
        }

        fn until(&self, what: &str, done: impl FnMut() -> bool) {
            check(what, wait(done), self.focused());
        }

        fn element(&self, id: &str) -> IUIAutomationElement {
            let find = || desk::find(&self.automation, &self.root, id);
            assert!(wait(|| find().is_ok()), "no {id}");
            find().unwrap()
        }

        fn rect(&self, id: &str) -> RECT {
            // SAFETY: a plain read.
            unsafe { self.element(id).CurrentBoundingRectangle() }.unwrap_or_default()
        }

        fn click(&self, id: &str) {
            let r = self.rect(id);
            desk::click(POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            });
        }

        fn key(&self, key: VIRTUAL_KEY) {
            desk::key_with(key, None);
        }

        fn key_with(&self, key: VIRTUAL_KEY, modifier: VIRTUAL_KEY) {
            desk::key_with(key, Some(modifier));
        }

        fn name(&self, id: &str) -> String {
            // SAFETY: a plain read.
            unsafe { self.element(id).CurrentName() }
                .unwrap_or_default()
                .to_string()
        }

        /// The identifier of the element with the keyboard.
        fn focused(&self) -> String {
            // SAFETY: plain reads.
            let id = unsafe {
                self.automation
                    .GetFocusedElement()
                    .and_then(|e| e.CurrentAutomationId())
            };
            id.unwrap_or_default().to_string()
        }

        fn invoke(&self, id: &str) {
            // SAFETY: a UI Automation client.
            let done = unsafe {
                self.element(id)
                    .GetCurrentPattern(UIA_InvokePatternId)
                    .and_then(|p| p.cast::<IUIAutomationInvokePattern>()?.Invoke())
            };
            check("invoke", done.is_ok(), done);
        }

        fn focus(&self, id: &str) {
            // SAFETY: a UI Automation client.
            let done = unsafe { self.element(id).SetFocus() };
            check("set the focus", done.is_ok(), done);
        }

        /// The controls are one under the other, as the core placed them, of
        /// WinUI's height at this scale, and read in that order.
        fn are_in_place(&self) {
            // SAFETY: a plain query.
            let scale = f64::from(unsafe { GetDpiForWindow(self.hwnd) }) / 96.0;
            let names = ["one", "two", "off", "keyed", "vanish", "disable", "back"];
            let rects: Vec<RECT> = names.iter().map(|n| self.rect(n)).collect();
            let height = (32.0 * scale).round() as i32;
            let step = (42.0 * scale).round() as i32;
            let near = |a: i32, b: i32| (a - b).abs() <= 1;
            let good = rects.windows(2).all(|r| near(r[1].top - r[0].top, step))
                && rects.iter().all(|r| near(r.bottom - r.top, height));
            check("places", good, (scale, rects));
            self.are_read("read in order", &names);
        }

        /// The buttons named so are read, and stand, in this order; no other
        /// row is there.
        fn are_read(&self, what: &str, names: &[&str]) {
            const ROWS: [&str; 5] = ["a", "b", "c", "new", "last"];
            let mut saw = Vec::new();
            let done = wait(|| {
                let read = desk::read_tree(self.hwnd.0 as isize).unwrap_or_default();
                let read = read.into_iter().map(|r| r.1);
                saw = read
                    .filter(|r| names.contains(&&**r) || ROWS.contains(&&**r))
                    .collect();
                saw == names
            });
            let tops: Vec<i32> = names.iter().map(|n| self.rect(n).top).collect();
            check(what, done && tops.is_sorted(), (saw, tops));
        }

        fn foreground(&self) -> bool {
            // SAFETY: a plain query.
            unsafe { GetForegroundWindow() == self.hwnd }
        }

        fn leave(&self) {
            let mut r = RECT::default();
            // SAFETY: a plain query.
            unsafe { GetWindowRect(self.hwnd, &mut r) }.unwrap();
            desk::click(POINT {
                x: r.right + 60,
                y: r.top + 60,
            });
            check("another window", wait(|| !self.foreground()), ());
        }

        fn come_back(&self) {
            let mut r = RECT::default();
            // SAFETY: a plain query.
            unsafe { GetWindowRect(self.hwnd, &mut r) }.unwrap();
            desk::click(POINT {
                x: (r.left + r.right) / 2,
                y: r.top + 15,
            });
            check("back again", wait(|| self.foreground()), ());
            self.settle();
        }

        fn print(&self) {
            let _ = desk::print_tree(self.hwnd, &[]);
        }

        fn look(&self, name: &str) {
            let _ = desk::capture_screen(&format!("{name}.bmp"));
            self.print();
        }
    }
}
