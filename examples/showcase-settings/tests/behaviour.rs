//! The Settings showcase's behaviour, headless (`WAVE4B.md` §3.4
//! acceptance): the reset alert, disabled propagation under "Allow
//! notifications", accessible names and descriptions, validation, the
//! pane search and the window title.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod settings;

use aluminium::headless::HeadlessUi;
use aluminium::{ButtonRole, WidgetId, WidgetKind, WindowId};
use settings::{Pane, Prefs};

const WINDOW: WindowId = WindowId(1);

fn launch() -> (HeadlessUi, Prefs) {
    let p = Prefs::new();
    let ui = HeadlessUi::new(settings::app(p));
    (ui, p)
}

fn go(ui: &mut HeadlessUi, p: Prefs, pane: Pane) {
    p.pane.set(Some(pane));
    ui.flush();
}

/// The visible, enabled-or-not control labelled `label` of `kind`.
fn control(ui: &HeadlessUi, kind: WidgetKind, label: &str) -> WidgetId {
    let found: Vec<WidgetId> = ui
        .widgets
        .iter()
        .filter(|(id, w)| {
            w.kind == kind && w.a11y_label.as_deref() == Some(label) && !ui.is_hidden(**id)
        })
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one visible {kind:?} labelled {label:?}, found {found:?}"
    );
    found[0]
}

#[test]
fn reset_asks_first_its_destructive_button_is_not_the_default_and_escape_cancels() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Advanced);
    p.text_size.set(20.0);
    ui.flush();

    ui.click("Reset All Settings…");
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.title, "Reset all settings?");
    let reset = alert
        .buttons
        .iter()
        .position(|b| b.title == "Reset")
        .expect("a Reset button");
    assert_eq!(alert.buttons[reset].role, ButtonRole::Destructive);
    assert!(
        alert.buttons.iter().all(|b| b.role != ButtonRole::Default),
        "no default button: Return chooses nothing ({:?})",
        alert.buttons
    );
    let cancel = alert
        .buttons
        .iter()
        .position(|b| b.role == ButtonRole::Cancel)
        .expect("a Cancel-role button, which Escape answers");

    // Escape answers the Cancel-role button: nothing is reset.
    ui.complete_alert(id, Some(cancel));
    assert_eq!(p.text_size.get(), 20.0);
    // Closing it without a button (Escape where the platform reports no
    // button) also leaves everything as it was.
    ui.click("Reset All Settings…");
    let (id, _) = ui.only_alert();
    ui.complete_alert(id, None);
    assert_eq!(p.text_size.get(), 20.0);

    // Reset does reset.
    ui.click("Reset All Settings…");
    let (id, alert) = ui.only_alert();
    let reset = alert
        .buttons
        .iter()
        .position(|b| b.title == "Reset")
        .unwrap();
    ui.complete_alert(id, Some(reset));
    assert_eq!(p.text_size.get(), 14.0);
}

#[test]
fn remove_account_asks_first_and_removes_only_on_the_destructive_button() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Accounts);
    ui.click("Remove Account…");
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.title, "Remove “Work”?");
    assert!(alert.buttons.iter().all(|b| b.role != ButtonRole::Default));
    let cancel = alert
        .buttons
        .iter()
        .position(|b| b.role == ButtonRole::Cancel)
        .unwrap();
    ui.complete_alert(id, Some(cancel));
    assert_eq!(p.accounts.get().len(), 3);
    // Escape where the platform reports no button removes nothing either.
    ui.click("Remove Account…");
    let (id, _) = ui.only_alert();
    ui.complete_alert(id, None);
    assert_eq!(p.accounts.get().len(), 3);

    ui.click("Remove Account…");
    let (id, alert) = ui.only_alert();
    let remove = alert
        .buttons
        .iter()
        .position(|b| b.title == "Remove")
        .unwrap();
    ui.complete_alert(id, Some(remove));
    let names: Vec<String> = p.accounts.get().iter().map(|a| a.name.get()).collect();
    assert_eq!(names, ["Ada Lovelace", "Family"]);
    assert_eq!(p.selected_account.get(), Some(1));
}

#[test]
fn with_allow_notifications_off_every_dependent_row_is_disabled_and_skipped_by_tab() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Notifications);
    let dependents = [
        (WidgetKind::Switch, "Mentions"),
        (WidgetKind::Switch, "Replies"),
        (WidgetKind::Switch, "Weekly summary"),
        (WidgetKind::Switch, "Enabled"),
    ];
    for (kind, label) in dependents {
        assert!(ui.widget(control(&ui, kind, label)).enabled, "{label}");
    }

    // The parts of the two times take the keys.
    let times = TIME_PARTS.map(|id| ui.find_by_test_id(id).expect(id));
    for id in times {
        assert!(ui.widget(id).enabled);
    }

    let allow = control(&ui, WidgetKind::Switch, "Allow notifications");
    ui.flip(allow);
    assert!(!p.allow_notifications.get());
    let mut disabled: Vec<WidgetId> = dependents
        .iter()
        .map(|&(kind, label)| control(&ui, kind, label))
        .collect();
    disabled.extend(times);
    for &id in &disabled {
        let w = ui.widget(id);
        assert!(!w.enabled, "{:?} is disabled", w.a11y_label);
    }

    // Tab from the master switch visits every focusable widget once round
    // the window and never lands on a dependent row.
    ui.focus(allow);
    let mut seen = Vec::new();
    for _ in 0..ui.widgets.len() {
        ui.tab(WINDOW, true);
        let Some(focused) = ui.focused() else { break };
        if focused == allow {
            break;
        }
        assert!(
            !disabled.contains(&focused),
            "Tab landed on disabled {:?}",
            ui.widget(focused).a11y_label
        );
        seen.push(focused);
    }
    assert!(!seen.is_empty(), "Tab moved focus");

    // Turning it back on enables them again.
    ui.flip(allow);
    for (&id, (_, label)) in disabled.iter().zip(dependents) {
        assert!(ui.widget(id).enabled, "{label} is enabled again");
    }
}

#[test]
fn each_control_is_named_by_its_field_and_described_by_its_help_and_error() {
    let (mut ui, p) = launch();
    // Help text is the description.
    let login = control(&ui, WidgetKind::Switch, "Open at login");
    assert_eq!(
        ui.widget(login).a11y_help.as_deref(),
        Some("Start in the background when you sign in.")
    );
    for (kind, label) in [
        (WidgetKind::Select, "Language"),
        (WidgetKind::RadioGroup, "Channel"),
        (WidgetKind::Switch, "Check automatically"),
    ] {
        control(&ui, kind, label);
    }

    // Errors are the description while they show.
    go(&mut ui, p, Pane::Advanced);
    let url = ui
        .find_by_test_id("advanced.server-url")
        .expect("URL field");
    assert_eq!(ui.widget(url).a11y_label.as_deref(), Some("Server URL"));
    assert!(ui.widget(url).a11y_help.as_deref().unwrap_or("").is_empty());
    ui.type_text(url, "not a url");
    assert!(ui.has_text("Enter a URL that starts with https://"));
    assert_eq!(
        ui.widget(url).a11y_help.as_deref(),
        Some("Enter a URL that starts with https://")
    );
    let port = ui.find_by_test_id("advanced.port").expect("port field");
    assert_eq!(ui.widget(port).a11y_label.as_deref(), Some("Port"));
    ui.type_text(port, "99999");
    assert_eq!(
        ui.widget(port).a11y_help.as_deref(),
        Some("Enter a port between 1 and 65535.")
    );
    ui.type_text(port, "443");
    assert!(!ui.has_text("Enter a port between 1 and 65535."));

    go(&mut ui, p, Pane::Accounts);
    control(&ui, WidgetKind::TextInput, "Display name");
    control(&ui, WidgetKind::SecureInput, "Password");
    control(&ui, WidgetKind::NumberInput, "Sync every");
}

#[test]
fn every_interactive_widget_on_every_pane_has_a_label() {
    let (mut ui, p) = launch();
    for pane in Pane::ALL {
        go(&mut ui, p, pane);
        let unlabeled: Vec<_> = ui
            .unlabeled_interactive()
            .into_iter()
            .map(|id| {
                let w = ui.widget(id);
                (w.kind, w.a11y_role, w.text.clone())
            })
            .collect();
        assert!(unlabeled.is_empty(), "{pane:?}: unlabelled {unlabeled:?}");
    }
}

#[test]
fn validation_messages_match_the_spec() {
    assert_eq!(settings::url_error("https://sync.example.com"), None);
    assert!(settings::url_error("not a url").is_some());
    assert!(settings::url_error("http://insecure.example").is_some());
    assert!(settings::url_error("https://").is_some());
    // A host is required: not just something after the scheme.
    for no_host in [
        "https://?x",
        "https:///path",
        "https://#top",
        "https://:443",
        "https://a..b",
        // A port outside 1–65535, or not a number.
        "https://host:99999",
        "https://host:0",
        "https://host:",
        "https://host:http",
        // Brackets that hold no IPv6 address, or junk after them.
        "https://[::1",
        "https://[not-v6]",
        "https://[::1]x",
        "https://[::1]:99999",
    ] {
        assert!(settings::url_error(no_host).is_some(), "{no_host:?}");
    }
    for ok in [
        "https://sync.example.com/",
        "https://sync.example.com:8443/path?q=1",
        "https://user@host",
        "https://localhost",
        "https://host:65535",
        "https://[::1]:8443/sync",
        "https://[2001:db8::1]/",
    ] {
        assert_eq!(settings::url_error(ok), None, "{ok:?}");
    }
    assert_eq!(settings::port_error("8443"), None);
    assert_eq!(settings::port_error("1"), None);
    assert_eq!(settings::port_error("65535"), None);
    for bad in ["0", "65536", "99999", "", "http"] {
        assert_eq!(
            settings::port_error(bad).as_deref(),
            Some("Enter a port between 1 and 65535."),
            "{bad:?}"
        );
    }
}

#[test]
fn search_filters_the_pane_list() {
    let (mut ui, p) = launch();
    for pane in Pane::ALL {
        assert!(ui.has_text(pane.title()));
    }
    p.query.set("notif".into());
    ui.flush();
    assert!(ui.has_text("Notifications"));
    for pane in [
        Pane::General,
        Pane::Appearance,
        Pane::Accounts,
        Pane::Advanced,
    ] {
        // The General pane's content stays shown; only the list filters.
        let in_sidebar = ui
            .widgets
            .iter()
            .any(|(id, w)| w.text == pane.title() && !ui.is_hidden(*id));
        assert!(!in_sidebar, "{pane:?} is filtered out");
    }
    // Row labels find their pane too.
    assert!(Pane::Accounts.matches("password"));
    assert!(Pane::Advanced.matches("PORT"));
    assert!(!Pane::General.matches("password"));
    p.query.set("zzz".into());
    ui.flush();
    assert!(ui.has_text("No Results"));
}

#[test]
fn the_window_is_titled_with_its_pane() {
    let (mut ui, p) = launch();
    assert_eq!(ui.windows[&WINDOW].title, "General");
    go(&mut ui, p, Pane::Accounts);
    assert_eq!(ui.windows[&WINDOW].title, "Accounts");
    go(&mut ui, p, Pane::Notifications);
    assert_eq!(ui.windows[&WINDOW].title, "Notifications");
}

#[test]
fn every_scene_name_is_known() {
    for scene in SCENES {
        assert!(settings::scene(Prefs::new(), scene).is_some(), "{scene}");
    }
    assert_eq!(settings::scene(Prefs::new(), "nope"), None);
}

/// The visible widgets' text, for "is it in the sidebar" checks.
fn shown(ui: &HeadlessUi, text: &str) -> bool {
    ui.widgets
        .iter()
        .any(|(id, w)| w.text == text && !ui.is_hidden(*id))
}

#[test]
fn typing_in_the_toolbar_search_field_filters_the_pane_list() {
    let (mut ui, p) = launch();
    let toolbar = ui.windows[&WINDOW].toolbar.clone().expect("a toolbar");
    let search = toolbar
        .items
        .iter()
        .find(|i| matches!(i.kind, aluminium::protocol::ToolbarItemKind::Search { .. }))
        .expect("a search field in the toolbar")
        .id;
    assert!(shown(&ui, "Advanced"));
    ui.deliver(aluminium::Event::ToolbarSearchChanged {
        window: WINDOW,
        item: search,
        text: "notif".into(),
    });
    ui.flush();
    assert_eq!(p.query.get(), "notif");
    assert!(shown(&ui, "Notifications"));
    assert!(!shown(&ui, "Advanced"), "the list follows the field");
}

#[test]
fn the_theme_setting_sets_the_window_appearance() {
    use aluminium::WindowAppearance;
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Appearance);
    assert_eq!(ui.windows[&WINDOW].appearance, WindowAppearance::System);
    // Through the Theme control's segments, as the user picks them.
    for (segment, theme, appearance) in [
        ("Dark", 2, WindowAppearance::Dark),
        ("Light", 1, WindowAppearance::Light),
        ("System", 0, WindowAppearance::System),
    ] {
        let label = ui
            .find_by_text(segment)
            .expect("the Theme control's segment");
        tap(&mut ui, label);
        assert_eq!(p.theme.get_untracked(), theme, "{segment}");
        assert_eq!(ui.windows[&WINDOW].appearance, appearance, "{segment}");
    }
}

/// Press and release the primary button at the middle of `id`.
fn tap(ui: &mut HeadlessUi, id: WidgetId) {
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let window = ui.window_of(id);
    ui.pointer_down(window, x, y, aluminium::PointerButton::Primary);
    ui.pointer_up(window, x, y, aluminium::PointerButton::Primary);
    ui.flush();
}

/// The fill of the preview's prominent button: its own background, or the
/// nearest painted ancestor's.
fn preview_button_fill(ui: &HeadlessUi) -> Option<aluminium::Rgba> {
    let id = ui.find_by_text("Button")?;
    let mut at = Some(id);
    while let Some(id) = at {
        let w = ui.widget(id);
        if let Some(fill) = w.background {
            return Some(fill);
        }
        at = match w.parent {
            aluminium::NativeParent::SurfaceContent(parent)
            | aluminium::NativeParent::ScrollContent(parent) => Some(parent),
            _ => None,
        };
    }
    None
}

#[test]
fn the_preview_follows_the_accent_colour() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Appearance);
    assert!(
        preview_button_fill(&ui).is_some(),
        "the preview button is filled"
    );
    // "System" is the theme's accent, which is blue by default: the five
    // named colours must each fill the preview differently.
    let mut fills = Vec::new();
    for i in 1..settings::ACCENTS.len() {
        // Click the swatch, as the user does.
        let name = settings::ACCENTS[i].0.to_lowercase();
        let swatch = ui
            .find_by_test_id(&format!("appearance.accent.{name}"))
            .expect("the swatch");
        tap(&mut ui, swatch);
        assert_eq!(p.accent.get_untracked(), i);
        let fill = preview_button_fill(&ui).expect("filled");
        assert!(
            !fills.contains(&fill),
            "accent {} ({}) fills the preview like an earlier one: {fill:?}",
            i,
            settings::ACCENTS[i].0
        );
        fills.push(fill);
    }
}

#[test]
fn the_banner_names_the_account_as_it_is_renamed() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Accounts);
    assert!(ui.has_text("Sign in again to keep “Work” in sync."));
    let name = control(&ui, WidgetKind::TextInput, "Display name");
    ui.type_text(name, "Office");
    ui.flush();
    assert!(
        ui.has_text("Sign in again to keep “Office” in sync."),
        "{:?}",
        ui.texts()
    );
}

#[test]
fn removing_an_account_disposes_its_data() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Accounts);
    ui.click("Add Account…");
    let account = p.selected().expect("the new account is selected");
    let password = control(&ui, WidgetKind::SecureInput, "Password");
    ui.type_text(password, "hunter2");
    ui.flush();
    assert_eq!(account.password.get_untracked(), "hunter2");
    ui.click("Remove Account…");
    let (id, alert) = ui.only_alert();
    let remove = alert
        .buttons
        .iter()
        .position(|b| b.title == "Remove")
        .unwrap();
    ui.complete_alert(id, Some(remove));
    assert!(p.account(account.id).is_none());
    assert!(
        account.password.try_with(|_| ()).is_err(),
        "the removed account's password is still alive"
    );
    assert!(account.name.try_with(|_| ()).is_err());
}

/// The capture scenes (`WAVE4B.md` §3.4), as `settings::scene` names them.
const SCENES: [&str; 10] = [
    "general",
    "appearance",
    "accounts",
    "accounts.banner-dismissed",
    "notifications",
    "notifications.disabled",
    "advanced.errors",
    "advanced.reset-alert",
    "compact",
    "search",
];

/// Each capture scene's accessibility tree, and its open alert, against
/// the snapshot in `tests/a11y/<scene>.txt` (`ALUMINIUM_BLESS=1` rewrites
/// them; review the diff). The trees come from the headless backend.
#[test]
fn every_capture_scene_matches_its_accessibility_snapshot() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/a11y");
    let bless = std::env::var("ALUMINIUM_BLESS").is_ok_and(|v| !v.is_empty() && v != "0");
    let mut failures = Vec::new();
    for name in SCENES {
        let p = Prefs::new();
        let size = settings::scene(p, name).expect("a known scene");
        let mut ui = HeadlessUi::new(settings::app_sized(p, size));
        ui.flush();
        let mut actual = ui.a11y_tree();
        if name == "advanced.reset-alert" {
            ui.click("Reset All Settings…");
            let (_, alert) = ui.only_alert();
            actual.push_str(&format!("alert {:?}\n", alert.title));
            for b in &alert.buttons {
                actual.push_str(&format!("  button {:?} {:?}\n", b.title, b.role));
            }
        }
        let path = dir.join(format!("{name}.txt"));
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, &actual).unwrap();
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(expected) if expected.replace("\r\n", "\n") == actual => {}
            Ok(_) => failures.push(format!("{name}: differs from {}", path.display())),
            Err(e) => failures.push(format!("{name}: {} ({e})", path.display())),
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n(ALUMINIUM_BLESS=1 rewrites them; review the diff)",
        failures.join("\n")
    );
}

#[test]
fn an_ordinary_launch_runs_the_export_and_a_capture_scene_holds_it_still() {
    // `main`'s own entry path with no environment: the export advances,
    // and a second export after a cancel advances too.
    let p = Prefs::new();
    let mut ui = HeadlessUi::new(settings::app_from_env(p, |_| None));
    ui.flush();
    assert_eq!(p.export.get(), Some(0.55));
    ui.advance_timers(2_000);
    ui.flush();
    let now = p.export.get().expect("still running");
    assert!(
        now > 0.6,
        "the export advances on an ordinary launch: {now}"
    );
    p.pane.set(Some(Pane::Advanced));
    ui.flush();
    ui.click("Cancel Export");
    ui.flush();
    assert_eq!(p.export.get(), None);
    ui.click("Export Diagnostics");
    ui.flush();
    assert_eq!(p.export.get(), Some(0.0));
    ui.advance_timers(2_000);
    ui.flush();
    let now = p.export.get().expect("still running");
    assert!(now > 0.1, "a new export advances too: {now}");

    // `SETTINGS_SCENE` set: the same progress however long it runs.
    let p = Prefs::new();
    let env = |name: &str| (name == "SETTINGS_SCENE").then(|| "advanced.errors".to_string());
    let mut ui = HeadlessUi::new(settings::app_from_env(p, env));
    ui.flush();
    ui.advance_timers(10_000);
    ui.flush();
    assert_eq!(p.export.get(), Some(0.55));
    assert!(ui.has_text("55%"));
}

/// What the quiet hours' pickers are made of, by test id.
const TIME_PARTS: [&str; 4] = [
    "notifications.from.hour",
    "notifications.from.minute",
    "notifications.to.hour",
    "notifications.to.minute",
];

/// POL-W16: the quiet hours read as times of day, their minutes always in
/// two digits: 22:00, and midnight too.
#[test]
fn quiet_hours_have_two_digit_minutes() {
    let (mut ui, p) = launch();
    go(&mut ui, p, Pane::Notifications);
    let shown = |ui: &HeadlessUi| {
        TIME_PARTS.map(|id| {
            let part = ui.absolute_frame(ui.find_by_test_id(id).expect(id));
            let inside = |f: aluminium::Rect| {
                let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
                x > part.x && x < part.x + part.width && y > part.y && y < part.y + part.height
            };
            let labels = ui.widgets.iter().filter(|(id, w)| {
                w.kind == WidgetKind::Label
                    && !ui.is_hidden(**id)
                    && inside(ui.absolute_frame(**id))
            });
            labels.map(|(_, w)| w.text.clone()).collect::<String>()
        })
    };
    assert_eq!(shown(&ui), ["22", "00", "07", "00"]);
    p.quiet_from.set(aluminium::prelude::Time::default());
    ui.flush();
    assert_eq!(shown(&ui), ["00", "00", "07", "00"]);
}
