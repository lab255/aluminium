//! Settings — a preferences-only sample app (`docs/design/WAVE4B.md` §3.4):
//! the direct comparison against System Settings, Windows Settings and
//! GNOME Settings, where grouped forms, validation and the settings
//! presentation are judged.
//!
//! * Five panes — General, Appearance, Accounts, Notifications and
//!   Advanced — declared once as `Settings` and `SettingsPane`s and shown
//!   in a sidebar of panes; a toolbar search field filters the pane list.
//!   The window is titled with the current pane.
//! * Every field type appears at least once: toggle, select, segmented,
//!   radio, slider, text, secure text, number, a button row, a read-only
//!   value (`LabeledContent`), a destructive button behind an `Alert`, a
//!   keyed list of accounts, two validation errors, a banner and inline
//!   progress. Changes apply at once; there is no OK or Cancel.
//! * The Appearance pane is live: Theme sets the window's appearance, and
//!   Accent and Text size restyle the preview group through a `ThemeScope`.
//! * With "Allow notifications" off, every row that depends on it is
//!   disabled (and so skipped by Tab).
//! * Every action is a `Command` (`App::commands`): the menus and the
//!   buttons in the panes derive from the same declarations.
//!
//! Nothing in this file differs by platform. The presets and idioms decide
//! the rows (a grouped box on macOS, separate cards on Windows, a boxed
//! list on GNOME), the section headers, the validation colour and how the
//! alerts are presented.
//!
//! The sample data is fixed, and nothing depends on the clock, the network
//! or the user's files (a capture scene holds the export's progress
//! still).
//!
//! Run natively:            cargo run -p showcase-settings
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p showcase-settings

use aluminium::components::layout::{Grid, GridCollapse, GridColumn};
use aluminium::components::shell::{
    Alert, AlertAction, Command, CommandButton, CommandGroup, CommandRole, Commands,
    NavigationSplit, Settings, SettingsPane, Sidebar, SidebarItem, SidebarSection, Toolbar,
    ToolbarItem,
};
use aluminium::controls::Segmented;
use aluminium::prelude::*;
use aluminium::reactive::{create_scope, dispose_scope, Scope};
use aluminium::view::icon;

/// The window's default size (`WAVE4B.md` §3.4); no token sizes a window.
const DEFAULT_SIZE: (f32, f32) = (820.0, 600.0);
/// The window's minimum size (`WAVE4B.md` §3.4): the compact layout, with
/// the sidebar collapsed behind a button.
const MIN_SIZE: (f32, f32) = (420.0, 480.0);

// ---------------------------------------------------------------------------
// Panes

/// The five panes, in sidebar order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pane {
    General,
    Appearance,
    Accounts,
    Notifications,
    Advanced,
}

impl Pane {
    pub const ALL: [Pane; 5] = [
        Pane::General,
        Pane::Appearance,
        Pane::Accounts,
        Pane::Notifications,
        Pane::Advanced,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Pane::General => "General",
            Pane::Appearance => "Appearance",
            Pane::Accounts => "Accounts",
            Pane::Notifications => "Notifications",
            Pane::Advanced => "Advanced",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Pane::General => Icon::Settings,
            Pane::Appearance => Icon::Sun,
            Pane::Accounts => Icon::Users,
            Pane::Notifications => Icon::Bell,
            Pane::Advanced => Icon::Warning,
        }
    }

    /// The pane's destination id (`WAVE4B.md` §3.1 rule 4): `nav.<pane>`.
    pub fn id(self) -> &'static str {
        match self {
            Pane::General => "nav.general",
            Pane::Appearance => "nav.appearance",
            Pane::Accounts => "nav.accounts",
            Pane::Notifications => "nav.notifications",
            Pane::Advanced => "nav.advanced",
        }
    }

    /// What the search field finds the pane by, besides its title: the
    /// labels of its rows.
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Pane::General => &[
                "language",
                "start page",
                "open at login",
                "updates",
                "channel",
            ],
            Pane::Appearance => &[
                "theme",
                "dark",
                "light",
                "accent",
                "colour",
                "color",
                "text size",
                "sidebar icon size",
                "reduce motion",
            ],
            Pane::Accounts => &["account", "email", "password", "sync", "sign in"],
            Pane::Notifications => &[
                "allow notifications",
                "mentions",
                "replies",
                "weekly summary",
                "quiet hours",
            ],
            Pane::Advanced => &["server", "url", "port", "cache", "diagnostics", "reset"],
        }
    }

    /// Whether the search `query` finds this pane (case-insensitive, on the
    /// title and the keywords). An empty query finds every pane.
    pub fn matches(self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || self.title().to_lowercase().contains(&query)
            || self.keywords().iter().any(|k| k.contains(&query))
    }
}

// ---------------------------------------------------------------------------
// State

/// One account. Its editable fields are signals, so the Selected account
/// form edits the account in place and the list follows.
#[derive(Clone, Copy)]
pub struct Account {
    pub id: u32,
    pub name: Signal<String>,
    pub email: Signal<String>,
    pub password: Signal<String>,
    pub sync_minutes: Signal<f64>,
    /// The account's sign-in has expired: the banner asks to sign in again.
    pub needs_sign_in: Signal<bool>,
    /// Owns the signals above: removing the account disposes it, so the
    /// account's data (its password included) goes with it.
    scope: Scope,
}

impl Account {
    fn new(id: u32, name: &str, email: &str, needs_sign_in: bool) -> Self {
        let (scope, (name, email, password, sync_minutes, needs_sign_in)) = create_scope(|| {
            (
                signal(name.to_string()),
                signal(email.to_string()),
                signal("correct horse".to_string()),
                signal(15.0),
                signal(needs_sign_in),
            )
        });
        Account {
            id,
            name,
            email,
            password,
            sync_minutes,
            needs_sign_in,
            scope,
        }
    }
}

/// The languages the Language row offers.
const LANGUAGES: [&str; 4] = ["English", "Deutsch", "Français", "日本語"];
/// The Text size slider's range, in points (a setting's domain, not a
/// layout value).
const TEXT_SIZES: (f64, f64) = (10.0, 24.0);
/// The Cache size slider's range, in gigabytes.
const CACHE_SIZES: (f64, f64) = (0.0, 10.0);
/// The default quiet hours, from and to: 22:00 and 07:00.
const QUIET_HOURS: (Time, Time) = match (Time::new(22, 0, 0), Time::new(7, 0, 0)) {
    (Ok(from), Ok(to)) => (from, to),
    _ => panic!("times of day"),
};
/// How much of the export each tick of its timer completes.
const EXPORT_STEP: f64 = 0.05;
/// The export timer's period, in milliseconds.
const EXPORT_TICK_MS: u64 = 400;

/// The accent swatches: the theme's own colour roles, so each preset (and
/// each appearance) supplies the colours and no literal is needed.
pub const ACCENTS: [(&str, ColorToken); 6] = [
    ("System", ColorToken::Accent),
    ("Blue", ColorToken::Info),
    ("Green", ColorToken::Success),
    ("Orange", ColorToken::Warning),
    ("Red", ColorToken::Danger),
    ("Graphite", ColorToken::SecondaryLabel),
];

/// The app's state: plain signals, created once, shared by the window and
/// the commands.
#[derive(Clone, Copy)]
pub struct Prefs {
    /// The pane shown (the sidebar's selection).
    pub pane: Signal<Option<Pane>>,
    /// The search field's text.
    pub query: Signal<String>,

    // General
    pub language: Signal<usize>,
    pub start_page: Signal<usize>,
    pub open_at_login: Signal<bool>,
    pub auto_update: Signal<bool>,
    pub channel: Signal<usize>,
    pub last_checked: Signal<String>,

    // Appearance
    pub theme: Signal<usize>,
    pub accent: Signal<usize>,
    pub text_size: Signal<f64>,
    pub sidebar_icons: Signal<usize>,
    pub reduce_motion: Signal<bool>,

    // Accounts
    pub accounts: Signal<Vec<Account>>,
    pub selected_account: Signal<Option<u32>>,
    pub next_account: Signal<u32>,
    pub banner_dismissed: Signal<bool>,

    // Notifications
    pub allow_notifications: Signal<bool>,
    pub mentions: Signal<bool>,
    pub replies: Signal<bool>,
    pub weekly_summary: Signal<bool>,
    pub quiet_hours: Signal<bool>,
    pub quiet_from: Signal<Time>,
    pub quiet_to: Signal<Time>,

    // Advanced
    pub server_url: Signal<String>,
    pub port: Signal<String>,
    pub cache_size: Signal<f64>,
    pub cache_used: Signal<String>,
    /// The diagnostics export's progress, `None` while none is running.
    pub export: Signal<Option<f64>>,
    /// Whether the export advances on its timer. A capture scene holds it
    /// still, so every capture shows the same progress.
    pub export_ticks: Signal<bool>,

    /// Ask to reset once the window is up (a capture aid: the reset alert
    /// scene).
    pub startup_reset_alert: Signal<bool>,
}

impl Prefs {
    pub fn new() -> Self {
        let prefs = Prefs {
            pane: signal(Some(Pane::General)),
            query: signal(String::new()),
            language: signal(0),
            start_page: signal(0),
            open_at_login: signal(false),
            auto_update: signal(false),
            channel: signal(0),
            last_checked: signal(String::new()),
            theme: signal(0),
            accent: signal(0),
            text_size: signal(0.0),
            sidebar_icons: signal(0),
            reduce_motion: signal(false),
            accounts: signal(vec![
                Account::new(1, "Ada Lovelace", "ada@example.com", false),
                Account::new(2, "Work", "ada@work.example", true),
                Account::new(3, "Family", "fam@example.com", false),
            ]),
            selected_account: signal(Some(2)),
            next_account: signal(4),
            banner_dismissed: signal(false),
            allow_notifications: signal(false),
            mentions: signal(false),
            replies: signal(false),
            weekly_summary: signal(false),
            quiet_hours: signal(false),
            quiet_from: signal(Time::default()),
            quiet_to: signal(Time::default()),
            server_url: signal(String::new()),
            port: signal(String::new()),
            cache_size: signal(0.0),
            cache_used: signal(String::new()),
            // The sample opens with an export under way, so its progress
            // shows (`WAVE4B.md` §3.4); its timer is frozen under test.
            export: signal(Some(0.55)),
            export_ticks: signal(true),
            startup_reset_alert: signal(false),
        };
        prefs.reset();
        prefs
    }

    /// Every setting back to its default. Accounts are data, not settings,
    /// and stay.
    pub fn reset(self) {
        batch(|| {
            self.language.set(0);
            self.start_page.set(0);
            self.open_at_login.set(true);
            self.auto_update.set(true);
            self.channel.set(0);
            self.last_checked.set("Today, 09:41".into());
            self.theme.set(0);
            self.accent.set(0);
            self.text_size.set(14.0);
            self.sidebar_icons.set(1);
            self.reduce_motion.set(false);
            self.allow_notifications.set(true);
            self.mentions.set(true);
            self.replies.set(true);
            self.weekly_summary.set(false);
            self.quiet_hours.set(true);
            self.quiet_from.set(QUIET_HOURS.0);
            self.quiet_to.set(QUIET_HOURS.1);
            self.server_url.set("https://sync.example.com".into());
            self.port.set("8443".into());
            self.cache_size.set(2.0);
            self.cache_used.set("1.2 GB used".into());
        });
    }

    /// The account `id`, if it exists.
    pub fn account(self, id: u32) -> Option<Account> {
        self.accounts
            .with(|all| all.iter().find(|a| a.id == id).copied())
    }

    /// The selected account, if any.
    pub fn selected(self) -> Option<Account> {
        self.selected_account.get().and_then(|id| self.account(id))
    }

    /// The first account whose sign-in has expired.
    pub fn expired(self) -> Option<Account> {
        self.accounts
            .with(|all| all.iter().find(|a| a.needs_sign_in.get()).copied())
    }

    fn add_account(self) {
        let id = self.next_account.get_untracked();
        self.next_account.set(id + 1);
        let account = Account::new(id, "New Account", "", false);
        self.accounts.update(|all| all.push(account));
        self.selected_account.set(Some(id));
    }

    fn remove_account(self, id: u32) {
        let removed = self.account(id);
        batch(|| {
            self.accounts.update(|all| all.retain(|a| a.id != id));
            let first = self
                .accounts
                .with_untracked(|all| all.first().map(|a| a.id));
            self.selected_account.set(first);
        });
        // Once nothing shows it any more: its signals go with it.
        if let Some(account) = removed {
            dispose_scope(account.scope);
        }
    }

    /// Ask before removing the selected account.
    fn confirm_remove_account(self) {
        let Some(account) = untrack(|| self.selected()) else {
            return;
        };
        let name = account.name.get_untracked();
        Alert::new(format!("Remove “{name}”?"))
            .message("Its settings are removed from this device. You can add it again later.")
            .action(AlertAction::destructive("Remove"))
            .action(AlertAction::cancel())
            .on_choose(move |chosen| {
                if chosen == Some(0) {
                    self.remove_account(account.id);
                }
            })
            .show();
    }

    /// Run one tick of the diagnostics export.
    fn advance_export(self) {
        if let Some(done) = self.export.get_untracked() {
            let next = done + EXPORT_STEP;
            self.export.set(if next >= 1.0 { None } else { Some(next) });
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Validation

/// The Server URL row's error, if any: an `https://` URL with a host (a
/// name, or an IPv6 address in brackets) and, if it has one, a port from 1
/// to 65535.
pub fn url_error(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://").unwrap_or("");
    // The authority: up to the path, query or fragment, after any user.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        // `[v6]` or `[v6]:port`.
        // After `]` comes nothing or `:port`; anything else (or no `]`)
        // leaves no valid host.
        match bracketed.split_once(']') {
            Some((v6, "")) => (Host::V6(v6), None),
            Some((v6, after)) => match after.strip_prefix(':') {
                Some(port) => (Host::V6(v6), Some(port)),
                None => (Host::V6(""), None),
            },
            None => (Host::V6(""), None),
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) => (Host::Name(host), Some(port)),
            None => (Host::Name(host_port), None),
        }
    };
    let valid_host = match host {
        Host::V6(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        Host::Name(name) => {
            !name.is_empty()
                && name.split('.').all(|label| {
                    !label.is_empty()
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
        }
    };
    let valid_port = port.is_none_or(|port| {
        port.chars().all(|c| c.is_ascii_digit()) && matches!(port.parse::<u32>(), Ok(1..=65535))
    });
    (!valid_host || !valid_port || rest.contains(char::is_whitespace))
        .then(|| "Enter a URL that starts with https://".to_string())
}

/// A URL's host, as written.
enum Host<'a> {
    Name(&'a str),
    V6(&'a str),
}

/// The Port row's error, if any.
pub fn port_error(port: &str) -> Option<String> {
    match port.trim().parse::<u32>() {
        Ok(1..=65535) => None,
        _ => Some("Enter a port between 1 and 65535.".to_string()),
    }
}

// ---------------------------------------------------------------------------
// Commands

/// Every command, declared once: the menus and the buttons in the panes
/// refer to them by id.
pub fn commands(p: Prefs) -> Commands {
    let mut commands = Commands::standard();
    // Go to a pane: View ▸ General (⌘1) … Advanced (⌘5).
    for (pane, key) in Pane::ALL.into_iter().zip('1'..='5') {
        commands = commands.command(
            CommandGroup::View,
            Command::new(format!("pane.{}", &pane.id()[4..]), pane.title())
                .icon(pane.icon())
                .shortcut(Shortcut::primary(key))
                .checked_with(move || p.pane.get() == Some(pane))
                .on_invoke(move || p.pane.set(Some(pane))),
        );
    }
    let maintenance = CommandGroup::Custom("Maintenance".into());
    commands
        .command(
            CommandGroup::File,
            Command::new("account.add", "Add Account…")
                .icon(Icon::Add)
                .on_invoke(move || {
                    p.add_account();
                    p.pane.set(Some(Pane::Accounts));
                }),
        )
        .command(
            CommandGroup::File,
            Command::new("account.remove", "Remove Account…")
                .icon(Icon::Remove)
                .role(CommandRole::Destructive)
                .enabled_with(move || p.selected().is_some())
                .on_invoke(move || p.confirm_remove_account()),
        )
        .command(
            maintenance.clone(),
            Command::new("updates.check", "Check Now")
                .icon(Icon::Refresh)
                .help("Check for updates now")
                .on_invoke(move || p.last_checked.set("Just now".into())),
        )
        .command(
            maintenance.clone(),
            Command::new("cache.clear", "Clear Cache")
                .icon(Icon::Delete)
                .enabled_with(move || p.cache_used.with(|u| !u.starts_with("Zero")))
                .on_invoke(move || p.cache_used.set("Zero KB used".into())),
        )
        .command(
            maintenance.clone(),
            Command::new("diagnostics.export", "Export Diagnostics")
                .icon(Icon::Download)
                .enabled_with(move || p.export.get().is_none())
                .on_invoke(move || p.export.set(Some(0.0))),
        )
        .command(
            maintenance.clone(),
            Command::new("diagnostics.cancel", "Cancel Export")
                .icon(Icon::Stop)
                .enabled_with(move || p.export.get().is_some())
                .on_invoke(move || p.export.set(None)),
        )
        .command(
            maintenance,
            Command::new("settings.reset", "Reset All Settings…")
                .role(CommandRole::Destructive)
                .confirm(reset_alert())
                .on_invoke(move || p.reset()),
        )
}

/// The alert Reset All Settings asks with: the destructive action is not
/// the default, and Escape cancels.
fn reset_alert() -> Alert {
    Alert::new("Reset all settings?")
        .message("Every setting returns to its default. Your accounts are kept.")
        .action(AlertAction::destructive("Reset"))
        .action(AlertAction::cancel())
}

// ---------------------------------------------------------------------------
// The settings

/// The five panes, as data. The window shows them in a sidebar of panes.
pub fn settings(p: Prefs) -> Settings {
    Settings::new()
        .pane(SettingsPane::new(
            Pane::General.title(),
            Pane::General.icon(),
            move || general(p),
        ))
        .pane(SettingsPane::new(
            Pane::Appearance.title(),
            Pane::Appearance.icon(),
            move || appearance(p),
        ))
        .pane(SettingsPane::new(
            Pane::Accounts.title(),
            Pane::Accounts.icon(),
            move || accounts(p),
        ))
        .pane(SettingsPane::new(
            Pane::Notifications.title(),
            Pane::Notifications.icon(),
            move || notifications(p),
        ))
        .pane(SettingsPane::new(
            Pane::Advanced.title(),
            Pane::Advanced.icon(),
            move || advanced(p),
        ))
}

/// A control and a trailing value or unit beside it ("14 pt", "minutes").
fn with_trailing(control: impl Into<View>, trailing: impl Into<View>) -> View {
    HStack::new()
        .align(Align::Center)
        .child(control)
        .child(trailing)
        .into()
}

/// Secondary text that follows `text`.
fn secondary(text: impl Fn() -> String + 'static) -> Text {
    Text::dynamic(text).color(ColorToken::SecondaryLabel)
}

fn general(p: Prefs) -> View {
    Form::new()
        .section(
            Section::new("Startup")
                .field(Field::new("Language", move || {
                    Select::new(LANGUAGES).bind(p.language)
                }))
                .field(Field::new("Start page", move || {
                    Segmented::new(["Home", "Recent", "New"]).bind(p.start_page)
                }))
                .field(
                    Field::toggle("Open at login", p.open_at_login)
                        .help("Start in the background when you sign in."),
                ),
        )
        .section(
            Section::new("Updates")
                .footer("Updates are downloaded in the background.")
                .field(Field::toggle("Check automatically", p.auto_update))
                .field(Field::new("Channel", move || {
                    RadioGroup::new(["Stable", "Beta", "Nightly"]).bind(p.channel)
                }))
                .content(LabeledContent::new("Last checked", move || {
                    with_trailing(
                        secondary(move || p.last_checked.get()),
                        Button::command("updates.check"),
                    )
                })),
        )
        .into()
}

fn appearance(p: Prefs) -> View {
    let form = Form::new().section(
        Section::untitled()
            .field(Field::new("Theme", move || {
                Segmented::new(["System", "Light", "Dark"]).bind(p.theme)
            }))
            .field(Field::new("Accent colour", move || swatches(p.accent)))
            .field(Field::new("Text size", move || {
                with_trailing(
                    Slider::new(TEXT_SIZES.0, TEXT_SIZES.1).bind(p.text_size),
                    secondary(move || format!("{} pt", p.text_size.get().round())),
                )
            }))
            .field(Field::new("Sidebar icon size", move || {
                Select::new(["Small", "Medium", "Large"]).bind(p.sidebar_icons)
            }))
            .field(Field::toggle("Reduce motion", p.reduce_motion)),
    );
    VStack::new()
        .spacing(Space::Group)
        .child(form)
        .child(preview(p))
        .into()
}

/// The accent swatches: one radio-like swatch per colour role.
fn swatches(accent: Signal<usize>) -> View {
    // Each swatch is a click target of the platform's minimum hit size
    // around a dot.
    let target = use_theme().with(|t| t.layout.min_hit_target);
    let mut row = HStack::new().align(Align::Center);
    for (i, (name, token)) in ACCENTS.into_iter().enumerate() {
        let dot = Surface::new()
            .width(SWATCH)
            .height(SWATCH)
            // Fully round: half the dot.
            .corner_radius(SWATCH / 2.0)
            .background(token)
            .align(Align::Center)
            .justify(Justify::Center)
            .child(show(
                move || accent.get() == i,
                || {
                    icon(Icon::Check)
                        // The check fills most of the dot, centred.
                        .size(SWATCH * 0.6)
                        .color(ColorToken::OnAccent)
                        .into()
                },
            ));
        row = row.child(
            Surface::new()
                .width(target)
                .height(target)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(dot)
                .a11y_role(AccessibilityRole::Button)
                .a11y_label(format!("{name} accent"))
                .a11y_selected(move || accent.get() == i)
                .test_id(format!("appearance.accent.{}", name.to_lowercase()))
                .on_click(move || accent.set(i)),
        );
    }
    row.into()
}

/// The swatch diameter: the macOS accent picker's dot. No token sizes a
/// colour dot.
const SWATCH: f32 = 20.0;

/// The preview group: the chosen accent and text size, through a
/// `ThemeScope` over this group only. Its controls are the themed tier,
/// which draws with the theme's accent (a native control draws with the
/// platform's).
fn preview(p: Prefs) -> View {
    let accent = p.accent;
    ThemeScope::modify_with(
        move |t| {
            let token = ACCENTS[accent.get().min(ACCENTS.len() - 1)].1;
            t.colors.accent = t.colors.get(token);
            t.control_style = ControlStyle::Themed;
        },
        move || {
            Group::new("Preview").child(
                HStack::new()
                    .align(Align::Center)
                    .child(
                        Text::new("The quick brown fox jumps over the lazy dog.")
                            .wrap()
                            // The user's chosen text size: the point of
                            // the preview.
                            .dynamic_font_size(move || p.text_size.get() as f32)
                            .grow(),
                    )
                    .child(Button::new("Button").button_style(ButtonStyle::Prominent)),
            )
        },
    )
    .into()
}

/// One row of the Accounts list.
#[derive(Clone, PartialEq)]
struct AccountRow {
    id: u32,
    name: String,
    email: String,
    expired: bool,
}

fn accounts(p: Prefs) -> View {
    let asks = move || !p.banner_dismissed.get() && p.expired().is_some();
    let banner = show(asks, move || {
        // A short title, and the account in a message that wraps, so
        // the actions stay in the window at its minimum width. The
        // message follows the account's name (the banner is rebuilt
        // when it changes).
        // TODO(WS-10A): a banner whose title wraps and whose actions
        // stack under its text when narrow.
        Dyn::new(move || {
            let name = p.expired().map(|a| a.name.get()).unwrap_or_default();
            Banner::new(Severity::Info, "Sign-in needed")
                .message(format!("Sign in again to keep “{name}” in sync."))
                .action("Sign In", move || {
                    if let Some(account) = p.expired() {
                        account.needs_sign_in.set(false);
                    }
                })
                .on_dismiss(move || p.banner_dismissed.set(true))
                .test_id("accounts.banner")
                .into()
        })
        .into()
    });
    // A list in a group rather than `Section::rows_keyed`: its rows are
    // selected, which a form's are not.
    let list = List::new(
        move || {
            p.accounts.with(|all| {
                all.iter()
                    .map(|a| AccountRow {
                        id: a.id,
                        name: a.name.get(),
                        email: a.email.get(),
                        expired: a.needs_sign_in.get(),
                    })
                    .collect::<Vec<_>>()
            })
        },
        |row| row.id,
        |row| {
            let mut item = ListRow::new(row.name.clone())
                .subtitle(row.email.clone())
                .icon(Icon::User);
            if row.expired {
                item = item.accessory(
                    icon(Icon::Warning)
                        .color(ColorToken::Warning)
                        .a11y_label("Needs sign-in"),
                );
            }
            item
        },
    )
    .label("Accounts")
    // The group's card is the list's: no box of its own inside it (R5-W16),
    // and no fill (below).
    .style(aluminium::components::content::ListStyle::Pane)
    .sizing(aluminium::components::content::ListSizing::FitContent)
    .selection(p.selected_account);
    let selected = Dyn::new(move || match p.selected_account.get() {
        Some(id) => match untrack(|| p.account(id)) {
            Some(account) => account_form(account),
            None => Column::new().into(),
        },
        None => EmptyState::new("No Account Selected")
            .message("Choose an account to edit it.")
            .into(),
    });
    VStack::new()
        .spacing(Space::Group)
        // The slot goes with the banner, or its gap would stay.
        .child(Column::new().hidden(move || !asks()).child(banner))
        // Add Account… in the group's footer row, under its list.
        .child(
            Group::new("Accounts")
                .child(on_the_group(list))
                .child(HStack::new().child(Button::command("account.add"))),
        )
        .child(selected)
        .child(
            HStack::new()
                .child(Spacer::new())
                .child(Button::command("account.remove")),
        )
        .into()
}

/// `list` with no fill of its own, so that the group's surface shows through
/// it: a list paints the control background, a slab inside a card (POL-G9).
fn on_the_group(list: impl Into<View>) -> View {
    ThemeScope::modify(|t| t.components.list.rest.background = None, list).into()
}

fn account_form(a: Account) -> View {
    Form::new()
        .section(
            Section::new("Selected account")
                .field(Field::new("Display name", move || {
                    TextInput::new().bind(a.name)
                }))
                .field(Field::new("Email", move || {
                    TextInput::new()
                        .bind(a.email)
                        .placeholder("name@example.com")
                }))
                .field(Field::new("Password", move || {
                    SecureInput::new().bind(a.password)
                }))
                .field(Field::new("Sync every", move || {
                    with_trailing(
                        NumberInput::new(1.0, 120.0)
                            .step(1.0)
                            // No width: the control's own has room for its
                            // number and its buttons on every platform.
                            .bind(a.sync_minutes),
                        Text::new("minutes").color(ColorToken::SecondaryLabel),
                    )
                })),
        )
        .into()
}

fn notifications(p: Prefs) -> View {
    let allow = p.allow_notifications;
    let dependent =
        move |label: &str, on: Signal<bool>| Field::new(label, move || Switch::new().bind(on));
    let quiet = move || allow.get() && p.quiet_hours.get();
    // The picker shows the hours and the minutes as the user's clock does,
    // with two digits for the minutes ("22:00").
    let time = move |label: &str, id: &'static str, at: Signal<Time>| {
        Field::new(label, move || {
            // In a row of its own: alone in a field it would be as wide as
            // a text field, and a time needs no more than its own width.
            Row::new().child(TimePicker::new(at).enabled(quiet).test_id(id))
        })
    };
    // The sections under the switch follow it, their labels dimmed with
    // their controls while it is off (R5-W6).
    Form::new()
        .section(Section::untitled().field(Field::toggle("Allow notifications", allow)))
        .section(
            Section::new("Notify me about")
                .enabled(allow)
                .field(dependent("Mentions", p.mentions))
                .field(dependent("Replies", p.replies))
                .field(dependent("Weekly summary", p.weekly_summary)),
        )
        .section(
            Section::new("Quiet hours")
                .enabled(allow)
                .footer("Notifications are silenced between these times.")
                .field(dependent("Enabled", p.quiet_hours))
                .field(time("From", "notifications.from", p.quiet_from))
                .field(time("To", "notifications.to", p.quiet_to)),
        )
        .into()
}

fn advanced(p: Prefs) -> View {
    let exporting = move || p.export.get().is_some();
    Form::new()
        .section(
            Section::new("Server")
                .field(
                    Field::new("Server URL", move || {
                        TextInput::new()
                            .bind(p.server_url)
                            .placeholder("https://")
                            .test_id("advanced.server-url")
                    })
                    .required(true)
                    .error_with(move || p.server_url.with(|u| url_error(u))),
                )
                .field(
                    Field::new("Port", move || {
                        TextInput::new().bind(p.port).test_id("advanced.port")
                    })
                    .required(true)
                    .error_with(move || p.port.with(|s| port_error(s))),
                ),
        )
        .section(
            Section::new("Storage")
                .field(Field::new("Cache size", move || {
                    with_trailing(
                        Slider::new(CACHE_SIZES.0, CACHE_SIZES.1).bind(p.cache_size),
                        secondary(move || format!("{:.0} GB", p.cache_size.get())),
                    )
                }))
                .content(LabeledContent::new("Clear cache", move || {
                    with_trailing(
                        secondary(move || p.cache_used.get()),
                        Button::command("cache.clear"),
                    )
                })),
        )
        // The row is "Export" under "Diagnostics": "diagnostics" at 200%
        // text is a word too wide for the label column at the minimum size.
        .section(
            Section::new("Diagnostics").content(LabeledContent::new("Export", move || {
                // The progress and its Cancel side by side, Cancel under
                // the progress when the row is too narrow for both.
                Grid::new()
                    .columns([GridColumn::fill(), GridColumn::fit()])
                    .spacing(Space::Control)
                    .align(Align::Center)
                    .collapse(GridCollapse::Stack)
                    .row([
                        show(exporting, move || {
                            ProgressView::tracking(move || p.export.get().unwrap_or(0.0))
                                .value_label_with(move || {
                                    format!("{:.0}%", p.export.get().unwrap_or(0.0) * 100.0)
                                })
                                .into()
                        }),
                        show(exporting, || Button::command("diagnostics.cancel").into()),
                    ])
                    .row([
                        View::from(Spacer::new()),
                        show(
                            move || !exporting(),
                            || Button::command("diagnostics.export").into(),
                        ),
                    ])
            })),
        )
        .section(
            Section::new("Reset")
                .footer("Your accounts are kept.")
                .content(LabeledContent::new("Reset all settings", || {
                    Button::command("settings.reset")
                })),
        )
        .into()
}

// ---------------------------------------------------------------------------
// The window

/// The sidebar of panes, filtered by the search field.
fn sidebar(p: Prefs) -> View {
    let list = Dyn::new(move || {
        let query = p.query.get();
        let panes: Vec<Pane> = Pane::ALL
            .into_iter()
            .filter(|pane| pane.matches(&query))
            .collect();
        if panes.is_empty() {
            return EmptyState::new("No Results")
                .message(format!("No settings match “{}”.", query.trim()))
                .into();
        }
        let section = panes
            .into_iter()
            .fold(SidebarSection::untitled(), |s, pane| {
                s.item(SidebarItem::new(pane, pane.title()).icon(pane.icon()))
            });
        Sidebar::new(p.pane)
            .label("Settings")
            .section(section)
            .into()
    })
    .grow();
    list.into()
}

/// `pane`'s content, in a page.
pub fn pane_view(p: Prefs, pane: Pane) -> View {
    let i = Pane::ALL.iter().position(|&x| x == pane).unwrap_or(0);
    let content = settings(p).panes.swap_remove(i).content;
    // Windows titles the pane in its content, as its Settings app does
    // (R5-W14); macOS and GNOME title the window with it instead, which
    // `ui` already does.
    let mut page = Page::new();
    if use_theme().with(|t| t.idiom.platform == aluminium::theme::Platform::Windows) {
        page = page.title(pane.title()).test_id("pane");
    }
    page.child(untrack(move || content())).into()
}

/// The current pane's content, in a page. The key makes another pane another
/// view, which starts with nothing typed and scrolled to its top.
fn content(p: Prefs) -> View {
    let shown = move || p.pane.get().unwrap_or(Pane::General);
    Dyn::new(move || pane_view(p, shown()).key(shown().title()))
        .grow()
        .into()
}

/// The window's content: the sidebar of panes beside the current pane.
/// While the window is open its title follows the pane, Theme sets its
/// appearance, and the diagnostics export advances.
pub fn ui(p: Prefs) -> View {
    // TODO(WS-10B2): `App::settings_window` (the settings as the app's only
    // window) when it lands; until then the window composes the panes.
    if let Some(window) = WindowHandle::current() {
        let opened = std::cell::Cell::new(true);
        effect(move || {
            let title = p.pane.get().unwrap_or(Pane::General).title();
            if !opened.replace(false) {
                window.set_title(title);
            }
        });
    }
    // The window's own setter, taken while it is built: the effect also
    // runs outside the window's handlers (a menu command, Reset's alert).
    let set_appearance = use_appearance_setter();
    effect(move || {
        let appearance = match p.theme.get() {
            1 => WindowAppearance::Light,
            2 => WindowAppearance::Dark,
            _ => WindowAppearance::System,
        };
        untrack(|| set_appearance(appearance));
    });
    let timer = aluminium::interval(EXPORT_TICK_MS, move || {
        if p.export_ticks.get_untracked() {
            p.advance_export();
        }
    });
    on_cleanup(move || timer.cancel());
    if p.startup_reset_alert.get_untracked() {
        // After the window is shown: one tick of the export timer's period.
        let once = aluminium::interval(EXPORT_TICK_MS, move || {
            if p.startup_reset_alert.get_untracked() {
                p.startup_reset_alert.set(false);
                reset_alert()
                    .on_choose(move |chosen| {
                        if chosen == Some(0) {
                            p.reset();
                        }
                    })
                    .show();
            }
        });
        on_cleanup(move || once.cancel());
    }
    NavigationSplit::new(move || sidebar(p), move || content(p))
        .collapse_below(SIDEBAR_EXPANDS_AT)
        .into()
}

/// The window width from which the sidebar shows beside the pane; below
/// it the sidebar collapses behind a button. Wider than the platforms'
/// 600-point compact width: beside the sidebar, the panes' widest rows
/// (Windows' cards, with their larger insets) need a 660-point window, and
/// this leaves a margin.
pub const SIDEBAR_EXPANDS_AT: f32 = 680.0;

/// The app: one window of `size`, the commands and the app's name.
pub fn app_sized(p: Prefs, (w, h): (f32, f32)) -> App {
    let (min_w, min_h) = MIN_SIZE;
    App::new()
        .name("Settings")
        .commands(move || commands(p))
        .window(
            Window::new(pane_title(p), move || ui(p))
                .size(w, h)
                .min_size(min_w, min_h)
                .toolbar(move || {
                    Toolbar::new()
                        .item(ToolbarItem::flexible_space())
                        .item(ToolbarItem::search("Search").bind(p.query))
                        .into()
                }),
        )
}

/// The current pane's title: the window's title.
fn pane_title(p: Prefs) -> &'static str {
    p.pane.get_untracked().unwrap_or(Pane::General).title()
}

/// The app at its default size.
pub fn app(p: Prefs) -> App {
    app_sized(p, DEFAULT_SIZE)
}

/// Put the app in the state of the capture scene `name` (`WAVE4B.md`
/// §3.4; `tests/visual/scenes/showcase-settings.scenes` drives the same states
/// through the UI). Returns the window size the scene is captured at, or
/// `None` for an unknown scene.
pub fn scene(p: Prefs, name: &str) -> Option<(f32, f32)> {
    let go = |pane| p.pane.set(Some(pane));
    // The export shows the same progress in every capture.
    p.export_ticks.set(false);
    match name {
        "general" => {}
        "appearance" => go(Pane::Appearance),
        "accounts" => go(Pane::Accounts),
        "accounts.banner-dismissed" => {
            go(Pane::Accounts);
            p.banner_dismissed.set(true);
        }
        "notifications" => go(Pane::Notifications),
        "notifications.disabled" => {
            go(Pane::Notifications);
            p.allow_notifications.set(false);
        }
        "advanced.errors" | "advanced.reset-alert" => {
            go(Pane::Advanced);
            p.server_url.set("not a url".into());
            p.port.set("99999".into());
        }
        "compact" => return Some(MIN_SIZE),
        "search" => p.query.set("notif".into()),
        _ => return None,
    }
    Some(DEFAULT_SIZE)
}

/// The app `main` runs, configured by the environment variables `var`
/// reads. An ordinary launch sets none of them. Two are capture aids for
/// native screenshots of a scene before the visual harness drives this
/// crate: `SETTINGS_SCENE=accounts` puts the app in a capture scene (see
/// [`scene`]; only then is the export held still), and
/// `SETTINGS_APPEARANCE=dark` goes through the app's own Theme setting.
pub fn app_from_env(p: Prefs, var: impl Fn(&str) -> Option<String>) -> App {
    let scene_name = var("SETTINGS_SCENE").filter(|s| !s.is_empty());
    let size = match &scene_name {
        Some(name) => scene(p, name).unwrap_or(DEFAULT_SIZE),
        None => DEFAULT_SIZE,
    };
    if var("SETTINGS_APPEARANCE").as_deref() == Some("dark") {
        p.theme.set(2);
    }
    if scene_name.as_deref() == Some("advanced.reset-alert") {
        p.startup_reset_alert.set(true);
    }
    app_sized(p, size)
}

fn main() -> Result<(), aluminium::AluError> {
    app_from_env(Prefs::new(), |name| std::env::var(name).ok()).run()
}
