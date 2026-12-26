//! Dev mode: an app's own code is replaced while it runs
//! (`docs/design/DEV_MODE.md`; for users, `docs/TYPESCRIPT.md`).
//!
//! A [`DevSession`] belongs to one app. It has the versions of the app's
//! files as text, takes whole change sets ([`ChangeSet`]) from its clients
//! ([`DevClient`]), has the app's script load each one as a new version, and
//! says what became of it as data ([`DevResult`]). A version that does not
//! start never replaces the one that runs. The session never writes a file,
//! and watches none: `alu dev` is a client that does.
//!
//! It is on only for a program that made a session and passed it to the
//! app's host. Nothing here reads the environment or the arguments.
//!
//! # The two sides
//!
//! Clients speak JSON, `{ id, method, params }` answered by `{ id, result }`
//! or `{ id, error: { code, message } }`, or the typed methods of
//! [`DevClient`], on any thread. The script's side is dev.js of the
//! `aluminium` package, on whatever thread runs the app's code; its host
//! passes messages on ([`AppLink`], [`DevSession::ask`],
//! [`DevSession::reply`]). The session is on neither: a thread of its own
//! runs one change set after the other, so it can tell when the script no
//! longer answers.

pub mod ffi;
mod script;
mod session;
mod versions;

pub use script::{AppLink, Settled};
pub use session::{DevClient, DevSession};
pub use versions::text_digest;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// The version of the dev protocol, which grows by names. It is not the
/// version of the ops (`PROTOCOL_VERSION`).
pub const DEV_PROTOCOL: u32 = 1;

/// What a client may do. A session has a ceiling ([`DevOptions::rights`]),
/// and each client gets no more than it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rights(u32);

/// cbindgen:ignore
impl Rights {
    pub const NONE: Rights = Rights(0);
    /// Status and errors.
    pub const READ: Rights = Rights(1);
    /// Apply, revert, restart and stop.
    pub const REPLACE: Rights = Rights(2);
    /// Act as the user.
    pub const INPUT: Rights = Rights(4);
    pub const ALL: Rights = Rights(7);

    /// The rights whose bits are set in `bits`; other bits are ignored.
    pub const fn from_bits(bits: u32) -> Rights {
        Rights(bits & Rights::ALL.0)
    }
    pub const fn bits(self) -> u32 {
        self.0
    }
    pub const fn contains(self, other: Rights) -> bool {
        self.0 & other.0 == other.0
    }
    /// What both have.
    pub const fn and(self, other: Rights) -> Rights {
        Rights(self.0 & other.0)
    }
    fn names(self) -> Vec<&'static str> {
        [
            (Rights::READ, "read"),
            (Rights::REPLACE, "replace"),
            (Rights::INPUT, "input"),
        ]
        .into_iter()
        .filter_map(|(right, name)| self.contains(right).then_some(name))
        .collect()
    }
}

impl std::ops::BitOr for Rights {
    type Output = Rights;
    fn bitor(self, other: Rights) -> Rights {
        Rights(self.0 | other.0)
    }
}

/// Why the session asks for a restart ([`DevOptions::on_restart`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RestartReason {
    /// A client asked.
    Asked,
    /// A change set touches a module that is not replaced.
    Pinned,
    /// A version was put in place only in part.
    CommitFailed,
    /// The app's code does not answer.
    Unresponsive,
}

/// What a reload does with the values of the app's signals.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum State {
    /// A signal keeps its value while the lines that make it are the same.
    #[default]
    Auto,
    /// Each starts with its first value.
    Reset,
}

/// Called with each reason to restart, on a thread of the session's.
pub type OnRestart = Box<dyn Fn(RestartReason) + Send + Sync>;

/// How a session behaves. Every default is the one for development by hand.
#[non_exhaustive]
pub struct DevOptions {
    /// The most any client may do. Default: read and replace.
    pub rights: Rights,
    /// The directory of the files that can be replaced. Default: the entry
    /// module's.
    pub root: Option<PathBuf>,
    /// Globs of paths under the root: modules that are loaded once and stay
    /// (`src/terminal/**`). A change to one needs a restart.
    pub pinned: Vec<String>,
    /// How long a version has to load and to build its windows. Default: 5
    /// seconds.
    pub load_timeout: Duration,
    /// How long one event may keep the app's code busy, where the engine can
    /// end it (QuickJS); `None`: as long as it likes. Default: 10 seconds.
    pub turn_timeout: Option<Duration>,
    /// How many versions stay, to go back to. Default: 20. The original and
    /// the last good one always do.
    pub history: usize,
    /// What becomes of a signal that says nothing itself
    /// (`signal(…, { reload })`). Default: it keeps its value.
    pub state: State,
    /// Restarts the app. Without it a client is told, and nothing else
    /// happens.
    pub on_restart: Option<OnRestart>,
}

impl Default for DevOptions {
    fn default() -> Self {
        DevOptions {
            rights: Rights::READ | Rights::REPLACE,
            root: None,
            pinned: Vec::new(),
            load_timeout: Duration::from_secs(5),
            turn_timeout: Some(Duration::from_secs(10)),
            history: 20,
            state: State::Auto,
            on_restart: None,
        }
    }
}

/// [`DevOptions`] as JSON, for hosts that are not Rust.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct WireOptions {
    rights: Vec<String>,
    root: Option<PathBuf>,
    pinned: Vec<String>,
    load_timeout_ms: u64,
    turn_timeout_ms: Option<u64>,
    history: usize,
    state: State,
}

impl Default for WireOptions {
    fn default() -> Self {
        let options = DevOptions::default();
        let ms = |d: Duration| d.as_millis() as u64;
        WireOptions {
            rights: options.rights.names().into_iter().map(Into::into).collect(),
            root: None,
            pinned: Vec::new(),
            load_timeout_ms: ms(options.load_timeout),
            turn_timeout_ms: options.turn_timeout.map(ms),
            history: options.history,
            state: options.state,
        }
    }
}

impl DevOptions {
    /// Read `{ rights, root, pinned, loadTimeoutMs, turnTimeoutMs, history, state }`;
    /// what is left out has its default, and a name that is not one of these
    /// is an error.
    pub fn from_json(json: &str) -> Result<DevOptions, String> {
        let wire: WireOptions =
            serde_json::from_str(json).map_err(|e| format!("invalid dev options: {e}"))?;
        Ok(DevOptions {
            rights: rights_of(&wire.rights)?,
            root: wire.root,
            pinned: wire.pinned,
            load_timeout: Duration::from_millis(wire.load_timeout_ms),
            turn_timeout: wire.turn_timeout_ms.map(Duration::from_millis),
            history: wire.history,
            state: wire.state,
            on_restart: None,
        })
    }
}

/// The rights with these names.
pub fn rights_of(names: &[impl AsRef<str>]) -> Result<Rights, String> {
    names.iter().try_fold(Rights::NONE, |rights, name| {
        Ok(rights
            | match name.as_ref() {
                "read" => Rights::READ,
                "replace" => Rights::REPLACE,
                "input" => Rights::INPUT,
                other => return Err(format!("no right is called '{other}'")),
            })
    })
}

/// Files to replace, together or not at all.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeSet {
    /// The driver's own name for it; it comes back in the result.
    pub id: String,
    /// The digest of the version it was made from.
    pub base: String,
    /// Each path (relative to the root, with `/`) and its new text, or
    /// `None` to remove the file.
    pub files: BTreeMap<String, Option<String>>,
    /// Go back at once if the new version reports an error while it draws.
    #[serde(default)]
    pub strict: bool,
}

impl ChangeSet {
    /// The change that brings `paths` to what they are on the disk now. A
    /// file that is not there is removed.
    pub fn from_files(
        root: &std::path::Path,
        paths: impl IntoIterator<Item = impl AsRef<str>>,
        id: impl Into<String>,
        base: impl Into<String>,
    ) -> std::io::Result<ChangeSet> {
        let mut files = BTreeMap::new();
        for path in paths {
            let path = path.as_ref();
            let text = match std::fs::read_to_string(root.join(path)) {
                Ok(text) => Some(text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            files.insert(path.to_string(), text);
        }
        Ok(ChangeSet {
            id: id.into(),
            base: base.into(),
            files,
            strict: false,
        })
    }
}

/// What kind of failure it was.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ErrorKind {
    /// A module is not JavaScript, or not TypeScript whose types can be
    /// taken out.
    Syntax,
    /// An import leads nowhere.
    Resolve,
    /// A module threw while it was loaded.
    Load,
    /// No module called `run`.
    NoWindows,
    /// A window's root threw.
    Root,
    /// The app reported it while it ran.
    Runtime,
    /// It took too long.
    Timeout,
    /// Aluminium's own code failed.
    Engine,
}

/// A place in a file as it was written: line and column count from 1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Relative to the root, with `/`.
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// One line of a stack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(flatten)]
    pub at: Place,
}

/// An error as data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DevError {
    pub kind: ErrorKind,
    pub message: String,
    /// Absent only when the engine did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Place>,
    /// The app's own frames, innermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<StackFrame>,
    /// What was running: `effect`, `Dyn builder`, `onInvoke handler`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// For `resolve`: where the module was looked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<String>,
    /// The version it happened in.
    pub version: u64,
}

impl DevError {
    /// An error with no more to it than this.
    pub fn new(kind: ErrorKind, message: impl Into<String>, version: u64) -> DevError {
        DevError {
            kind,
            message: message.into(),
            at: None,
            stack: Vec::new(),
            context: None,
            tried: Vec::new(),
            version,
        }
    }
}

/// What became of a change set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Applied,
    NeedsRestart,
    Failed,
}

/// Why it was not applied.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Reason {
    /// It was made from a version that does not run.
    StaleBase,
    /// It names a file that is not under the root.
    OutsideRoot,
    /// It names a file that is not replaced while the app runs.
    Pinned,
    CommitFailed,
    Unresponsive,
    /// It reported errors while it drew, and `strict` put the version before
    /// back.
    RevertedAfterErrors,
    /// The same, but the version before did not start again, or drew with errors: those of
    /// both are in the result, and neither is whole.
    RestoreFailed,
    Timeout,
    /// A module did not load: a syntax error, an import, a throw.
    Load,
    Root,
    NoWindows,
    /// There is no such version (any more).
    NoVersion,
    /// The app ended.
    Stopped,
}

/// What stayed as it was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Kept {
    pub nodes: u32,
    pub signals: u32,
    pub slots: Vec<String>,
}

/// A signal that has its first value again, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostSignal {
    /// `path:line`.
    pub at: String,
    /// `lineChanged`, `ambiguous`, `shape`, `notPlainData`, `tooLarge` or
    /// `version`.
    pub reason: String,
    /// How many signals were made there, if it was more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// What the author can do to keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<String>,
}

/// What did not stay.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Lost {
    /// Views that were mounted anew, with what they held.
    pub remounted: Vec<String>,
    pub signals: Vec<LostSignal>,
    /// Alerts and file dialogs whose promise was settled with `null`.
    pub requests: u32,
    pub timers: u32,
    pub dialogs: u32,
}

/// How long the steps took, in milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Times {
    pub load: f64,
    pub build: f64,
    pub commit: f64,
    /// From the request until the core had the ops; absent for an app that
    /// no backend runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<f64>,
}

/// The answer to a change set.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DevResult {
    /// The change set's.
    pub id: String,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// The version that runs now, and its digest.
    pub version: u64,
    pub digest: String,
    /// Why it was not applied.
    pub errors: Vec<DevError>,
    /// It was applied, and reported these while it drew.
    pub runtime_errors: Vec<DevError>,
    pub kept: Kept,
    pub lost: Lost,
    /// What an open window does not follow: `window 1: width`.
    pub ignored: Vec<String>,
    /// Advice on code that a reload had to work around.
    pub warnings: Vec<String>,
    /// The fields of `keep`'s objects that were set while the code loaded,
    /// when the version before still ran: `connection.onData`. They stay as
    /// they are, also when the load failed.
    pub kept_changed: Vec<String>,
    pub ms: Times,
}

/// Which version to go back to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Target {
    /// The one that ran before this one.
    Previous,
    /// The last one that reported no error.
    LastGood,
    /// The app as it was started.
    Original,
    Version(u64),
}

/// Why a request was not carried out at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DevRefusal {
    /// `rights`, `unknownMethod`, `badRequest` or `notRunning`.
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for DevRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DevRefusal {}

/// Something that happened, for clients that did not ask.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct DevEvent {
    /// `result`, `error`, `status` or `restart`.
    pub event: &'static str,
    /// A [`DevResult`], a [`DevError`], what `status` answers, or
    /// `{ reason }`.
    pub data: Value,
}
