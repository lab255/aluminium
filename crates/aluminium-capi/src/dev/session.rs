//! The session: its state, the thread that applies one change set after the
//! other, and its clients.

use super::script::{AppLink, Loaded};
use super::versions::{is_module, text_digest, Root, Version};
use super::{
    ChangeSet, DevError, DevEvent, DevOptions, DevRefusal, DevResult, ErrorKind, Kept, Lost,
    Outcome, Place, Reason, RestartReason, Rights, Target, Times, DEV_PROTOCOL,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// How much longer than a load may take the session waits for its answer.
const GRACE: Duration = Duration::from_millis(1000);
/// How long it waits for the core to have the ops, to measure that.
const SETTLE: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Starting,
    /// It runs; `error` while there are errors to show.
    Running,
    /// Neither version is whole.
    Broken,
    Unresponsive,
    Stopped,
}

/// A version that was put in place.
struct Applied {
    number: u64,
    id: String,
    version: Version,
    /// It reported no error so far.
    good: bool,
}

pub(super) struct Inner {
    pub state: State,
    pub root: Root,
    /// The entry module, relative to the root.
    entry: String,
    pub link: Option<Arc<AppLink>>,
    headless: bool,
    /// Oldest first; the last one runs.
    applied: Vec<Applied>,
    /// The version that is being loaded, or was the last to fail.
    loading: Option<(u64, Version)>,
    /// The load failed, and nothing was applied since.
    failed: bool,
    next: u64,
    /// The version whose answer is waited for, and the answer.
    pub waiting: Option<u64>,
    pub answer: Option<Loaded>,
    pub errors: Vec<DevError>,
    pub windows: Value,
    pub notes: Vec<String>,
}

impl Inner {
    fn current(&self) -> Option<&Applied> {
        self.applied.last()
    }

    /// The files of version `number`, if it runs or is on its way.
    pub fn version_mut(&mut self, number: u64) -> Option<&mut Version> {
        match &mut self.loading {
            Some((n, version)) if *n == number => return Some(version),
            _ => {}
        }
        let applied = self.applied.iter_mut().rev();
        applied
            .into_iter()
            .find(|a| a.number == number)
            .map(|a| &mut a.version)
    }

    /// The version that was loading runs now.
    pub fn start_over(&mut self, number: u64, id: String) {
        let mut version = self.loading.take().map(|(_, v)| v).unwrap_or_default();
        version.settle();
        self.applied.push(Applied {
            number,
            id,
            version,
            good: true,
        });
        self.state = State::Running;
        self.failed = false;
        self.errors.clear();
    }

    /// The version that runs is not a good one, if there are errors.
    pub fn mark_errors(&mut self) {
        let Some(current) = self.applied.last_mut() else {
            return;
        };
        let own = |e: &DevError| e.version == current.number && e.kind != ErrorKind::Load;
        if self.errors.iter().any(own) {
            current.good = false;
        }
    }

    /// Forget old versions: not the original, nor the last good one.
    fn prune(&mut self, history: usize) {
        while self.applied.len() > history.max(2) {
            let last_good = self.applied.iter().rposition(|a| a.good);
            let end = self.applied.len() - 2;
            match (1..end).find(|&i| Some(i) != last_good) {
                Some(i) => drop(self.applied.remove(i)),
                None => return,
            }
        }
    }

    fn state_name(&self) -> &'static str {
        match self.state {
            State::Starting => "starting",
            State::Running if self.errors.is_empty() => "running",
            State::Running => "error",
            State::Broken => "broken",
            State::Unresponsive => "unresponsive",
            State::Stopped => "stopped",
        }
    }

    fn watched(&self) -> BTreeSet<String> {
        let loading = self.loading.as_ref().filter(|_| self.failed);
        let running = self.current().map(|a| &a.version);
        let versions = running.into_iter().chain(loading.map(|(_, v)| v));
        let mut paths: BTreeSet<String> = versions
            .flat_map(|v| v.reached.iter().chain(v.pinned.keys()))
            .cloned()
            .collect();
        paths.extend(self.errors.iter().flat_map(|e| e.tried.iter().cloned()));
        paths
    }

    fn status(&self) -> Value {
        let files = |version: &Version| {
            let own = version.files.iter().map(|(path, text)| {
                json!({ "path": path, "digest": text_digest(text), "pinned": false })
            });
            let pinned = version
                .pinned
                .iter()
                .map(|(path, digest)| json!({ "path": path, "digest": digest, "pinned": true }));
            own.chain(pinned).collect::<Vec<_>>()
        };
        let current = self.current();
        let last_good = self.applied.iter().rev().find(|a| a.good);
        let mut status = json!({
            "state": self.state_name(),
            "version": current.map(|a| a.number),
            "digest": current.map(|a| a.version.digest()),
            "change": current.map(|a| &a.id),
            "lastGood": last_good.map(|a| a.number),
            "root": self.root.dir,
            "modules": current.map(|a| files(&a.version)).unwrap_or_default(),
            "watched": self.watched(),
            "windows": self.windows,
            "errors": self.errors,
            "indicator": "title",
            "notes": self.notes,
        });
        if let (true, Some((number, version))) = (self.failed, &self.loading) {
            status["failed"] = json!({ "version": number, "modules": files(version) });
        }
        status
    }
}

type Listener = dyn Fn(&DevEvent) + Send + Sync;

pub(super) struct Shared {
    options: DevOptions,
    inner: Mutex<Inner>,
    /// `Inner` changed: the app started or ended, or a load has its answer.
    pub changed: Condvar,
    listeners: Mutex<Vec<Weak<Listener>>>,
    jobs: Mutex<Sender<Job>>,
}

/// What the session's thread does, one after the other.
struct Job {
    what: Change,
    done: Box<dyn FnOnce(Result<DevResult, DevRefusal>) + Send>,
}

enum Change {
    Set(ChangeSet),
    Back { id: String, to: Target },
}

/// An app's dev mode. Clones are the same session.
#[derive(Clone)]
pub struct DevSession {
    pub(super) shared: Arc<Shared>,
}

impl DevSession {
    /// Turn dev mode on, for the app the session is given to.
    pub fn new(options: DevOptions) -> DevSession {
        let (jobs, work) = channel::<Job>();
        let root = Root {
            dir: options.root.clone().unwrap_or_default(),
            pinned: options.pinned.clone(),
            ignores_case: false,
        };
        let shared = Arc::new(Shared {
            options,
            inner: Mutex::new(Inner {
                state: State::Starting,
                root,
                entry: String::new(),
                link: None,
                headless: false,
                applied: Vec::new(),
                loading: None,
                failed: false,
                next: 0,
                waiting: None,
                answer: None,
                errors: Vec::new(),
                windows: json!([]),
                notes: Vec::new(),
            }),
            changed: Condvar::new(),
            listeners: Mutex::default(),
            jobs: Mutex::new(jobs),
        });
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("aluminium-dev".into())
            // It ends once the last session and client are gone.
            .spawn(move || {
                while let Ok(Job { what, done }) = work.recv() {
                    let Some(shared) = weak.upgrade() else { return };
                    done(shared.change(what));
                }
            })
            .expect("the system starts a thread");
        DevSession { shared }
    }

    /// A client in this process, for any thread, with those of `rights` that
    /// the session allows.
    pub fn client(&self, rights: Rights) -> DevClient {
        DevClient {
            shared: self.shared.clone(),
            rights: rights.and(self.shared.options.rights),
            wanted: Arc::default(),
            keep: Mutex::default(),
        }
    }

    /// How long the app's code may take: for a version to load, and for one
    /// event.
    pub fn timeouts(&self) -> (Duration, Option<Duration>) {
        (
            self.shared.options.load_timeout,
            self.shared.options.turn_timeout,
        )
    }

    /// For the app's host: the session is `link`'s app's from now on, whose
    /// version 0 is loaded next. Returns the root directory, and the entry
    /// module relative to it. An app that failed to start can be followed by
    /// another try.
    pub fn bind(&self, link: AppLink) -> Result<(PathBuf, String), String> {
        let show = |e: std::io::Error, path: &std::path::Path| {
            format!("cannot open {}: {e}", path.display())
        };
        let entry = link
            .entry
            .canonicalize()
            .map_err(|e| show(e, &link.entry))?;
        let dir = match &self.shared.options.root {
            Some(root) => root.canonicalize().map_err(|e| show(e, root))?,
            None => entry.parent().map(Into::into).unwrap_or_default(),
        };
        let relative = entry.strip_prefix(&dir).map_err(|_| {
            format!(
                "{} is not under the root {}",
                entry.display(),
                dir.display()
            )
        })?;
        let parts: Vec<_> = relative.iter().map(|p| p.to_string_lossy()).collect();
        let name = parts.join("/");
        if !is_module(&name) {
            return Err(format!(
                "{}: dev mode replaces .ts, .mts, .tsx, .js, .mjs and .jsx files",
                entry.display()
            ));
        }
        let mut inner = self.shared.inner();
        if inner.link.is_some() && !inner.applied.is_empty() {
            return Err("the session has an app already: make one for each".into());
        }
        if inner.root.is_pinned(&name) {
            return Err(format!("the entry module {name} cannot be pinned"));
        }
        // The entry module is there, so its name says what the disk makes of
        // another case.
        let swapped: String = name.chars().map(swap_case).collect();
        inner.root.ignores_case = dir
            .join(&swapped)
            .canonicalize()
            .is_ok_and(|same| same == entry);
        inner.root.dir = dir.clone();
        inner.entry = name.clone();
        inner.headless = link.headless;
        inner.link = Some(Arc::new(link));
        inner.loading = Some((0, Version::default()));
        inner.next = 1;
        inner.state = State::Starting;
        inner.failed = false;
        inner.errors.clear();
        Ok((dir, name))
    }

    /// For the app's host: version 0 did not start, for this reason. Also if
    /// the script said that it did: it may be given up on before the host has
    /// its first frame.
    pub fn did_not_start(&self, error: DevError) {
        {
            let mut inner = self.shared.inner();
            if !inner.applied.is_empty() {
                let first = inner.applied.swap_remove(0);
                inner.applied.clear();
                inner.loading = Some((first.number, first.version));
            }
            inner.errors.push(error.clone());
            inner.failed = true;
        }
        self.shared.tell("error", json!(error));
        self.shared.tell_status();
    }

    /// For the app's host: why the first version did not start.
    pub fn failure(&self) -> Option<DevError> {
        let inner = self.shared.inner();
        inner.errors.last().filter(|_| inner.failed).cloned()
    }

    /// For a host that learns only after [`bind`](Self::bind) that the app
    /// runs without a window.
    pub fn runs_headless(&self) {
        self.shared.inner().headless = true;
    }

    /// For the app's host: the app ended.
    pub fn stopped(&self) {
        self.shared.stopped();
    }

    /// Every file that the version that runs, or the one that failed, has
    /// loaded or looked for; relative to the root. What a watcher watches.
    pub fn watched(&self) -> BTreeSet<String> {
        self.shared.inner().watched()
    }

    /// The text that the version that runs has of `path`.
    pub fn source(&self, path: &str) -> Option<String> {
        let inner = self.shared.inner();
        let text = inner.current()?.version.files.get(path)?;
        Some(text.to_string())
    }
}

impl Shared {
    pub fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn link(&self) -> Option<Arc<AppLink>> {
        self.inner().link.clone()
    }

    pub fn tell(&self, event: &'static str, data: Value) {
        let listeners: Vec<_> = {
            let mut all = self
                .listeners
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            all.retain(|l| l.strong_count() > 0);
            all.iter().filter_map(Weak::upgrade).collect()
        };
        // Outside the lock: a listener may ask for something at once.
        let event = DevEvent { event, data };
        for listener in listeners {
            listener(&event);
        }
    }

    pub fn tell_status(&self) {
        let status = self.inner().status();
        self.tell("status", status);
    }

    fn restart(&self, reason: RestartReason) {
        self.tell("restart", json!({ "reason": reason }));
        if let Some(restart) = &self.options.on_restart {
            restart(reason);
        }
    }

    pub fn stopped(&self) {
        {
            let mut inner = self.inner();
            if inner.state == State::Stopped {
                return;
            }
            inner.state = State::Stopped;
        }
        self.changed.notify_all();
        self.tell_status();
    }

    /// A result that says why nothing was loaded.
    fn refused(&self, id: &str, reason: Reason, errors: Vec<DevError>) -> DevResult {
        let inner = self.inner();
        let current = inner.current();
        DevResult {
            id: id.into(),
            outcome: match reason {
                Reason::Pinned | Reason::CommitFailed | Reason::Unresponsive => {
                    Outcome::NeedsRestart
                }
                _ => Outcome::Failed,
            },
            reason: Some(reason),
            version: current.map_or(0, |a| a.number),
            digest: current.map(|a| a.version.digest()).unwrap_or_default(),
            errors,
            runtime_errors: Vec::new(),
            kept: Kept::default(),
            lost: Lost::default(),
            ignored: Vec::new(),
            warnings: Vec::new(),
            kept_changed: Vec::new(),
            ms: Times::default(),
        }
    }

    /// Carry out a change, on the session's thread.
    fn change(&self, change: Change) -> Result<DevResult, DevRefusal> {
        if !self.wait_until_started() {
            return Err(refusal("notRunning", "the app is not running yet"));
        }
        let result = match change {
            Change::Set(set) => self.apply(set),
            Change::Back { id, to } => self.go_back(id, to),
        };
        self.tell("result", json!(result));
        self.tell_status();
        let restart = match (result.outcome, result.reason) {
            (Outcome::NeedsRestart, Some(Reason::Pinned)) => RestartReason::Pinned,
            (Outcome::NeedsRestart, Some(Reason::Unresponsive)) => RestartReason::Unresponsive,
            (Outcome::NeedsRestart, _) => RestartReason::CommitFailed,
            _ => return Ok(result),
        };
        self.restart(restart);
        Ok(result)
    }

    /// Whether the app started, if need be in a while.
    fn wait_until_started(&self) -> bool {
        let inner = self.inner();
        if inner.link.is_none() || inner.failed && inner.applied.is_empty() {
            return false;
        }
        let limit = self.options.load_timeout + GRACE;
        let (inner, _) = self
            .changed
            .wait_timeout_while(inner, limit, |i| i.state == State::Starting)
            .unwrap_or_else(PoisonError::into_inner);
        inner.state != State::Starting
    }

    fn apply(&self, set: ChangeSet) -> DevResult {
        let ChangeSet {
            id,
            base,
            files,
            strict,
        } = set;
        let mut version = {
            let inner = self.inner();
            let current = inner
                .current()
                .map(|a| a.version.next())
                .unwrap_or_default();
            if current.digest() != base {
                drop(inner);
                return self.refused(&id, Reason::StaleBase, Vec::new());
            }
            current
        };
        let root = self.inner().root.clone();
        let mut wrong: Option<(Reason, DevError)> = None;
        let mut set: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
        for (path, text) in files {
            let (reason, why) = match root.canonical(&version, &path) {
                None => (Reason::OutsideRoot, "is not under the root".into()),
                Some(is) if is.outside => (
                    Reason::Pinned,
                    "is a link that leads out of the root: the app loads it once".into(),
                ),
                Some(is) if root.is_pinned(&is.path) => (Reason::Pinned, "is pinned".into()),
                Some(is) if !is_module(&is.path) => (
                    Reason::Pinned,
                    "is not a module that can be replaced".into(),
                ),
                Some(is) => match set.get(&is.path) {
                    Some((other, given)) if *given != text => (
                        Reason::Load,
                        format!("is the same file as {other}, with another text"),
                    ),
                    _ => {
                        version.set(&is.path, text.as_deref());
                        set.insert(is.path, (path, text));
                        continue;
                    }
                },
            };
            let mut error =
                DevError::new(ErrorKind::Load, format!("{path} {why}"), self.inner().next);
            error.at = Some(Place {
                path,
                line: 1,
                column: 1,
            });
            // Outside the root goes first: no restart makes that right.
            if wrong.is_none() || reason == Reason::OutsideRoot {
                wrong = Some((reason, error));
            }
        }
        if let Some((reason, error)) = wrong {
            return self.refused(&id, reason, vec![error]);
        }
        self.load(id, version, strict)
    }

    fn go_back(&self, id: String, to: Target) -> DevResult {
        let version = {
            let inner = self.inner();
            let all = &inner.applied;
            let found = match to {
                Target::Previous => all.iter().rev().nth(1),
                Target::LastGood => all.iter().rev().find(|a| a.good),
                Target::Original => all.first(),
                Target::Version(number) => all.iter().find(|a| a.number == number),
            };
            found.map(|a| a.version.next())
        };
        match version {
            Some(version) => self.load(id, version, false),
            None => self.refused(&id, Reason::NoVersion, Vec::new()),
        }
    }

    /// Have the script load `version`. With `strict`, one that reports an
    /// error while it draws is followed by the one that ran before it.
    fn load(&self, id: String, version: Version, strict: bool) -> DevResult {
        let before = self.inner().current().map(|a| a.version.next());
        let result = self.attempt(&id, version);
        // One of the code that was replaced, as it ended, is no fault of the
        // new version, and going back would not undo it.
        let own = |e: &DevError| e.version == result.version;
        if !strict || result.outcome != Outcome::Applied || !result.runtime_errors.iter().any(own) {
            return result;
        }
        let back = self.attempt(&id, before.unwrap_or_default());
        // One that reports errors itself has not drawn what it drew before:
        // where it failed, the windows still show the version with the errors.
        let whole = !back
            .runtime_errors
            .iter()
            .any(|e| e.version == back.version);
        if back.outcome == Outcome::Applied && whole {
            return DevResult {
                outcome: Outcome::Failed,
                reason: Some(Reason::RevertedAfterErrors),
                errors: result.runtime_errors,
                ..back
            };
        }
        // The version with the errors is still in the windows, if in part.
        let reason = match back.reason {
            Some(ended @ (Reason::Unresponsive | Reason::Stopped)) => ended,
            _ => {
                self.inner().state = State::Broken;
                Reason::RestoreFailed
            }
        };
        DevResult {
            outcome: match reason {
                Reason::Stopped => Outcome::Failed,
                _ => Outcome::NeedsRestart,
            },
            reason: Some(reason),
            errors: [result.runtime_errors, back.errors, back.runtime_errors].concat(),
            runtime_errors: Vec::new(),
            ..back
        }
    }

    fn attempt(&self, id: &str, version: Version) -> DevResult {
        let started = Instant::now();
        let ended = match self.inner().state {
            State::Broken => Some(Reason::CommitFailed),
            State::Unresponsive => Some(Reason::Unresponsive),
            State::Stopped => Some(Reason::Stopped),
            State::Starting | State::Running => None,
        };
        if let Some(reason) = ended {
            return self.refused(id, reason, Vec::new());
        }
        let number = {
            let mut inner = self.inner();
            let number = inner.next;
            inner.next += 1;
            inner.loading = Some((number, version));
            inner.failed = false;
            inner.waiting = Some(number);
            inner.answer = None;
            number
        };
        let timeout = self.options.load_timeout.as_millis() as u64;
        let state = self.options.state;
        let load =
            json!({ "cmd": "load", "version": number, "timeoutMs": timeout, "state": state })
                .to_string();
        let sent = self.link().is_some_and(|link| (link.send)(load));
        let loaded = if sent {
            self.wait_for_answer(number)
        } else {
            None
        };
        match loaded {
            Some(loaded) => self.finished(id, number, loaded, started),
            None if !sent || self.inner().state == State::Stopped => {
                self.stopped();
                self.refused(id, Reason::Stopped, Vec::new())
            }
            None => {
                {
                    let mut inner = self.inner();
                    inner.waiting = None;
                    inner.state = State::Unresponsive;
                }
                let message = format!(
                    "the app's code does not answer: is it in an endless loop? (waited {:.1} s)",
                    started.elapsed().as_secs_f32()
                );
                let mut error = DevError::new(ErrorKind::Timeout, message, number);
                error.at = Some(self.entry_place());
                self.inner().errors.push(error.clone());
                self.refused(id, Reason::Unresponsive, vec![error])
            }
        }
    }

    /// Where an error is that no line is to blame for.
    fn entry_place(&self) -> Place {
        Place {
            path: self.inner().entry.clone(),
            line: 1,
            column: 1,
        }
    }

    /// Wait for what the script says to version `number`.
    fn wait_for_answer(&self, number: u64) -> Option<Loaded> {
        // The script may be in the middle of an event, which has its own
        // time where the engine can end it.
        let turn = match self.link()?.host.as_str() {
            "quickjs" => self.options.turn_timeout.unwrap_or(Duration::from_secs(60)),
            _ => Duration::ZERO,
        };
        let limit = self.options.load_timeout + turn + GRACE;
        let (mut inner, _) = self
            .changed
            .wait_timeout_while(self.inner(), limit, |i| {
                i.waiting == Some(number) && i.state != State::Stopped
            })
            .unwrap_or_else(PoisonError::into_inner);
        inner.answer.take()
    }

    fn finished(&self, id: &str, number: u64, loaded: Loaded, started: Instant) -> DevResult {
        {
            let mut inner = self.inner();
            match loaded.outcome {
                Outcome::Applied => {
                    // Errors that came after the result are its own too.
                    let since: Vec<_> = inner
                        .errors
                        .iter()
                        .filter(|e| e.version == number)
                        .cloned()
                        .collect();
                    inner.start_over(number, id.into());
                    inner.errors.extend(loaded.runtime_errors.iter().cloned());
                    inner.errors.extend(since);
                    inner.mark_errors();
                    inner.prune(self.options.history);
                }
                Outcome::NeedsRestart => {
                    inner.state = State::Broken;
                    inner.errors.extend(loaded.errors.iter().cloned());
                }
                Outcome::Failed => {
                    inner.failed = true;
                    // What another attempt said is no news any more.
                    let current = inner.current().map(|a| a.number);
                    inner.errors.retain(|e| Some(e.version) == current);
                    inner.errors.extend(loaded.errors.iter().cloned());
                }
            }
            if let Some(windows) = loaded.windows {
                inner.windows = windows;
            }
        }
        let mut ms = loaded.ms;
        if loaded.outcome == Outcome::Applied {
            ms.applied = self.settle(started);
        }
        let inner = self.inner();
        let current = inner.current();
        DevResult {
            id: id.into(),
            outcome: loaded.outcome,
            reason: loaded.reason,
            version: current.map_or(0, |a| a.number),
            digest: current.map(|a| a.version.digest()).unwrap_or_default(),
            errors: loaded.errors,
            runtime_errors: loaded.runtime_errors,
            kept: loaded.kept,
            lost: loaded.lost,
            ignored: loaded.ignored,
            warnings: loaded.warnings,
            kept_changed: loaded.kept_changed,
            ms,
        }
    }

    /// How long it took until the core had what the script sent.
    fn settle(&self, started: Instant) -> Option<f64> {
        let link = self.link()?;
        let settled = link.settled.as_ref()?;
        let (tell, told) = channel();
        let runs = settled(Box::new(move || {
            let _ = tell.send(Instant::now());
        }));
        let at = runs.then(|| told.recv_timeout(SETTLE).ok()).flatten()?;
        Some(at.duration_since(started).as_secs_f64() * 1000.0)
    }
}

fn swap_case(c: char) -> char {
    match c {
        'a'..='z' => c.to_ascii_uppercase(),
        c => c.to_ascii_lowercase(),
    }
}

fn refusal(code: &'static str, message: impl Into<String>) -> DevRefusal {
    DevRefusal {
        code,
        message: message.into(),
    }
}

/// Who drives a session. It works on any thread, and from several at once.
pub struct DevClient {
    shared: Arc<Shared>,
    rights: Rights,
    /// The events it asked for; all of them until it does.
    wanted: Arc<Mutex<Option<BTreeSet<String>>>>,
    /// Its listeners, which end with it.
    keep: Mutex<Vec<Arc<Listener>>>,
}

/// What an answered request hands on.
type Done = Box<dyn FnOnce(Result<Value, DevRefusal>) + Send>;

impl DevClient {
    pub fn rights(&self) -> Rights {
        self.rights
    }

    /// Carry out one request, and wait for its answer. Not for the thread
    /// that the app runs on, which has work to do for `apply` and `revert`.
    pub fn request(&self, method: &str, params: Value) -> Result<Value, DevRefusal> {
        let (tell, told) = channel();
        self.start(
            method,
            params,
            Box::new(move |answer| {
                let _ = tell.send(answer);
            }),
        );
        told.recv()
            .unwrap_or_else(|_| Err(refusal("notRunning", "the session ended")))
    }

    /// Carry out one request; `done` gets the answer, on some thread.
    pub fn start(&self, method: &str, params: Value, done: Done) {
        match self.quick(method, &params) {
            Ok(Some(answer)) => done(Ok(answer)),
            Err(refused) => done(Err(refused)),
            Ok(None) => match change_of(method, params) {
                Err(refused) => done(Err(refused)),
                Ok(what) => self.enqueue(what, Box::new(move |r| done(r.map(|r| json!(r))))),
            },
        }
    }

    /// Carry out a request in JSON: `{ id, method, params }`. `done` gets
    /// `{ id, result }` or `{ id, error }`.
    pub fn start_json(&self, message: &str, done: Box<dyn FnOnce(String) + Send>) {
        #[derive(Deserialize)]
        struct Request {
            #[serde(default)]
            id: Value,
            method: String,
            #[serde(default)]
            params: Value,
        }
        let Request { id, method, params } = match serde_json::from_str(message) {
            Ok(request) => request,
            Err(e) => {
                let refused = refusal("badRequest", format!("invalid request: {e}"));
                return done(json!({ "id": null, "error": refused }).to_string());
            }
        };
        self.start(
            &method,
            params,
            Box::new(move |answer| {
                done(match answer {
                    Ok(result) => json!({ "id": id, "result": result }).to_string(),
                    Err(refused) => json!({ "id": id, "error": refused }).to_string(),
                })
            }),
        );
    }

    fn enqueue(&self, what: Change, done: Box<dyn FnOnce(Result<DevResult, DevRefusal>) + Send>) {
        let jobs = self
            .shared
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // The thread lives as long as `shared` does.
        let _ = jobs.send(Job { what, done });
    }

    /// What needs no reload is answered at once, whatever the app does.
    fn quick(&self, method: &str, params: &Value) -> Result<Option<Value>, DevRefusal> {
        let needs = match method {
            "hello" => Rights::NONE,
            "status" | "errors" | "subscribe" => Rights::READ,
            "apply" | "revert" | "restart" | "stop" => Rights::REPLACE,
            other => {
                return Err(refusal(
                    "unknownMethod",
                    format!("there is no method '{other}'"),
                ))
            }
        };
        if !self.rights.contains(needs) {
            let name = needs.names().join(", ");
            return Err(refusal(
                "rights",
                format!("'{method}' needs the right '{name}'"),
            ));
        }
        let shared = &self.shared;
        Ok(Some(match method {
            "hello" => {
                let inner = shared.inner();
                let link = inner.link.as_deref();
                json!({
                    "devProtocol": DEV_PROTOCOL,
                    "rights": self.rights.names(),
                    "app": inner.entry,
                    "host": link.map(|l| &l.host),
                    "headless": inner.headless,
                })
            }
            "status" => shared.inner().status(),
            "errors" => json!(shared.inner().errors),
            "subscribe" => {
                let events: Option<BTreeSet<String>> =
                    serde_json::from_value(params["events"].clone())
                        .map_err(|e| refusal("badRequest", format!("events: {e}")))?;
                *self.wanted.lock().unwrap_or_else(PoisonError::into_inner) = events;
                json!({})
            }
            "restart" => {
                shared.restart(RestartReason::Asked);
                json!({ "accepted": shared.options.on_restart.is_some() })
            }
            "stop" => {
                let link = shared
                    .link()
                    .ok_or_else(|| refusal("notRunning", "there is no app"))?;
                (link.quit)();
                json!({})
            }
            _ => return Ok(None),
        }))
    }

    /// Call `listener` with every event the client may see, on the thread
    /// where it happens, until the client is dropped. It must not wait for a
    /// request of its own.
    pub fn on_event(&self, listener: impl Fn(&DevEvent) + Send + Sync + 'static) {
        if !self.rights.contains(Rights::READ) {
            return;
        }
        let wanted = self.wanted.clone();
        let listener: Arc<Listener> = Arc::new(move |event: &DevEvent| {
            let wants = match &*wanted.lock().unwrap_or_else(PoisonError::into_inner) {
                Some(events) => events.contains(event.event),
                None => true,
            };
            if wants {
                listener(event);
            }
        });
        let mut all = self
            .shared
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.push(Arc::downgrade(&listener));
        self.keep
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(listener);
    }

    /// The events from now on.
    pub fn events(&self) -> Receiver<DevEvent> {
        let (tell, told) = channel();
        let tell = Mutex::new(tell);
        self.on_event(move |event| {
            let _ = tell
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(event.clone());
        });
        told
    }

    /// Replace files, all of them or none, and wait for what became of it.
    pub fn apply(&self, change: &ChangeSet) -> Result<DevResult, DevRefusal> {
        self.wait_for("apply", Change::Set(change.clone()))
    }

    /// Put an earlier version in place again, as a new one.
    pub fn revert(&self, to: Target) -> Result<DevResult, DevRefusal> {
        self.wait_for(
            "revert",
            Change::Back {
                id: String::new(),
                to,
            },
        )
    }

    fn wait_for(&self, method: &str, what: Change) -> Result<DevResult, DevRefusal> {
        self.quick(method, &Value::Null)?;
        let (tell, told) = channel();
        self.enqueue(
            what,
            Box::new(move |answer| {
                let _ = tell.send(answer);
            }),
        );
        told.recv()
            .unwrap_or_else(|_| Err(refusal("notRunning", "the session ended")))
    }

    /// The errors to show: of the version that runs, and of the last one that
    /// failed.
    pub fn errors(&self) -> Result<Vec<DevError>, DevRefusal> {
        self.quick("errors", &Value::Null)?;
        Ok(self.shared.inner().errors.clone())
    }

    /// The digest of the version that runs, for [`ChangeSet::base`].
    pub fn digest(&self) -> Result<String, DevRefusal> {
        self.quick("status", &Value::Null)?;
        let inner = self.shared.inner();
        Ok(inner
            .current()
            .map(|a| a.version.digest())
            .unwrap_or_default())
    }
}

fn change_of(method: &str, params: Value) -> Result<Change, DevRefusal> {
    let bad = |e: serde_json::Error| refusal("badRequest", format!("{method}: {e}"));
    if method == "apply" {
        return serde_json::from_value(params).map(Change::Set).map_err(bad);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Back {
        to: Value,
        #[serde(default)]
        id: String,
    }
    let Back { to, id } = serde_json::from_value(params).map_err(bad)?;
    let to = match (&to, to.as_u64()) {
        (_, Some(number)) => Target::Version(number),
        (Value::String(name), _) if name == "previous" => Target::Previous,
        (Value::String(name), _) if name == "lastGood" => Target::LastGood,
        (Value::String(name), _) if name == "original" => Target::Original,
        _ => {
            let message =
                "revert: `to` is 'previous', 'lastGood', 'original' or a version's number";
            return Err(refusal("badRequest", message));
        }
    };
    Ok(Change::Back { id, to })
}

/// Digests of the running version's files, by path: for a watcher.
impl DevSession {
    /// Each file of the version that runs, with the digest of its text;
    /// pinned ones with `true`.
    pub fn modules(&self) -> BTreeMap<String, (String, bool)> {
        let inner = self.shared.inner();
        let Some(Applied { version, .. }) = inner.current() else {
            return BTreeMap::new();
        };
        let own = version
            .files
            .iter()
            .map(|(p, t)| (p.clone(), (text_digest(t), false)));
        let pinned = version
            .pinned
            .iter()
            .map(|(p, d)| (p.clone(), (d.clone(), true)));
        own.chain(pinned).collect()
    }
}
