//! Download decisions belong to the core. Backends see only destination,
//! refusal and cancellation, never the policy for choosing between them.
use super::{context, CoreInner, PendingFileDialog, UiCore};
use crate::protocol::*;
use crate::tree::{DownloadInfo, EventMask, NativePath, NodeEventKind, NodeId, Op};
use crate::view::presentation;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, VecDeque},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavigationAnswer {
    Allow,
    Deny,
    Download,
}
impl From<bool> for NavigationAnswer {
    fn from(b: bool) -> Self {
        if b {
            Self::Allow
        } else {
            Self::Deny
        }
    }
}

#[derive(Clone, Debug)]
pub struct DownloadLimits {
    pub live: usize,
    pub live_in_app: usize,
    pub panels: Option<usize>,
    pub within: Duration,
}
impl DownloadLimits {
    // Reserve a quarter of both budgets for the trusted main frame,
    // including while WebKit is still waiting for headers.
    fn admits(&self, trusted: bool, in_view: usize, in_app: usize) -> bool {
        let ceiling = |limit: usize| if trusted { limit } else { limit - limit / 4 };
        in_view < ceiling(self.live) && in_app < ceiling(self.live_in_app)
    }
}
impl Default for DownloadLimits {
    fn default() -> Self {
        Self {
            live: 8,
            live_in_app: 32,
            panels: Some(3),
            within: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DownloadStrings {
    pub title: String,
    pub message: String,
    pub more: String,
    pub page_title: String,
    pub page_message: String,
    pub page_more: String,
    pub file_title: String,
    pub file_message: String,
    pub file_more: String,
    pub allow: String,
    pub refuse: String,
}
impl Default for DownloadStrings {
    fn default() -> Self {
        Self {
            title: "Save a file from {host}".into(),
            message: "From {host}".into(),
            more: "“{host}” wants to save more files".into(),
            page_title: "Save a file from a web page".into(),
            page_message: "From a web page".into(),
            page_more: "A web page wants to save more files".into(),
            file_title: "Save a file from a local file".into(),
            file_message: "From a local file".into(),
            file_more: "A local file wants to save more files".into(),
            allow: "Allow".into(),
            refuse: "Refuse".into(),
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Settings {
    pub navigation: Option<crate::view::NavigationPolicy>,
    pub limits: DownloadLimits,
    pub strings: DownloadStrings,
    pub handler: Option<Rc<dyn Fn(DownloadRequest)>>,
    pub missed: Option<Rc<dyn Fn(DownloadsMissed)>>,
    pub node: Option<NodeId>,
}

type Core = Rc<RefCell<CoreInner>>;
type Listener = Rc<dyn Fn(WebDownloadState)>;
#[derive(Default)]
struct Decision {
    answer: RefCell<Option<DownloadAnswer>>,
    cancel: Cell<bool>,
    listener: RefCell<Option<Listener>>,
    closed: Cell<bool>,
    // The engine can fail before the app has answered a held question.
    // Keep that single terminal report alive with the request.
    end: RefCell<Option<WebDownloadState>>,
}
/// An active download. Dropping the handle leaves the transfer running.
#[derive(Clone)]
pub struct Download(Rc<Decision>);
impl Download {
    pub fn cancel(&self) {
        self.0.cancel.set(true);
    }
    /// Listen for progress and the end of this transfer. If it ended while
    /// the request was held, the listener runs before this method returns.
    pub fn on_change(self, f: impl Fn(WebDownloadState) + 'static) -> Self {
        let end = self.0.end.take();
        if let Some(end) = end {
            crate::batch(|| f(end));
        } else if !self.0.closed.get() {
            self.0.listener.replace(Some(Rc::new(f)));
        }
        self
    }
}

/// A request may be held for a later decision. Dropping it refuses the file.
/// Check trusted() before writing without confirmation.
pub struct DownloadRequest {
    request: WebDownloadRequest,
    decision: Rc<Decision>,
}
impl DownloadRequest {
    /// The app's download number, independent of the engine's.
    pub fn id(&self) -> u64 {
        self.request.download
    }
    pub fn name(&self) -> &str {
        &self.request.name
    }
    pub fn url(&self) -> &str {
        &self.request.url
    }
    pub fn mime(&self) -> &str {
        &self.request.mime
    }
    pub fn size(&self) -> Option<u64> {
        self.request.size
    }
    pub fn origin(&self) -> Option<&str> {
        self.request.origin.as_deref()
    }
    pub fn trusted(&self) -> bool {
        self.request.trusted
    }
    pub fn user_initiated(&self) -> Option<bool> {
        self.request.user_initiated
    }
    fn answer(self, a: DownloadAnswer) -> Download {
        *self.decision.answer.borrow_mut() = Some(a);
        Download(self.decision.clone())
    }
    /// Fail with Exists if another file occupies the path, even at completion.
    pub fn save_to(self, path: impl AsRef<Path>) -> Download {
        self.answer(DownloadAnswer::Save {
            path: NativePath::from_path(path.as_ref()),
            overwrite: false,
        })
    }
    /// Permit replacing an existing file, including a link itself.
    pub fn save_over(self, path: impl AsRef<Path>) -> Download {
        self.answer(DownloadAnswer::Save {
            path: NativePath::from_path(path.as_ref()),
            overwrite: true,
        })
    }
    /// Ask the user to choose where to save this file.
    pub fn ask(self) -> Download {
        self.answer(DownloadAnswer::Ask { name: None })
    }
    pub fn ask_as(self, name: impl Into<String>) -> Download {
        self.answer(DownloadAnswer::Ask {
            name: Some(name.into()),
        })
    }
    pub fn refuse(self) -> Download {
        self.answer(DownloadAnswer::Refuse)
    }
    /// Refuse without keeping a handle.
    pub fn cancel(self) {
        self.decision.cancel.set(true);
    }
}
impl Drop for DownloadRequest {
    fn drop(&mut self) {
        self.decision
            .answer
            .borrow_mut()
            .get_or_insert(DownloadAnswer::Refuse);
    }
}

#[derive(PartialEq, Eq)]
enum Stage {
    Asked,
    Panel,
    Running,
    Ending,
}
struct Entry {
    req: WebDownloadRequest,
    window: WindowId,
    stage: Stage,
    client: Option<NodeId>,
    report: bool,
    decision: Rc<Decision>,
    timer: Option<u64>,
    dialog: Option<u64>,
    replacement: Option<std::path::PathBuf>,
    confirmation: Option<u64>,
    confirmed: bool,
    progress: Option<Duration>,
}
impl Drop for Entry {
    fn drop(&mut self) {
        // remove_download parks the entry for disposal outside the core
        // borrow. Break listener -> Download -> listener even on teardown,
        // when no terminal event will arrive.
        self.decision.closed.set(true);
        self.decision.listener.take();
    }
}
// Trusted main-frame exports have a separate budget. Within each
// budget a grant applies to one origin, a refusal to all of them.
#[derive(Default)]
struct Panels {
    shown: VecDeque<(Duration, Option<String>)>,
    blocked: bool,
    allowing: HashMap<Option<String>, Duration>,
}

#[derive(Default)]
pub(super) struct Downloads {
    next: u64,
    entries: BTreeMap<u64, Entry>,
    panels: HashMap<(WidgetId, bool), Panels>,
    clock: Option<Duration>,
    start: Option<Instant>,
    queue: VecDeque<Mutation>,
}
const MAX: u64 = (1 << 53) - 1;
impl Downloads {
    fn reset_panels(&mut self, id: WidgetId) {
        self.panels.remove(&(id, true));
        self.panels.remove(&(id, false));
    }
    fn now(&mut self) -> Duration {
        self.clock
            .unwrap_or_else(|| self.start.get_or_insert_with(Instant::now).elapsed())
    }
}
impl UiCore {
    pub(crate) fn set_download_clock(&self, ms: u64) {
        self.inner.borrow_mut().downloads.clock = Some(Duration::from_millis(ms));
    }
    /// Apply the same live limits while the engine is still awaiting
    /// response headers. Counts include pending and running transfers. The
    /// backend reports what is refused with [`Event::WebDownloadsMissed`].
    pub fn can_begin_download(
        &self,
        id: WidgetId,
        trusted: bool,
        in_view: usize,
        in_app: usize,
    ) -> bool {
        let c = self.inner.borrow();
        c.running()
            && c.window_of_widget(id).is_some()
            && settings(&c, id).limits.admits(trusted, in_view, in_app)
    }

    /// A native sheet can outlive its requesting view.
    pub fn window_alert_pending(&self, id: u64) -> bool {
        presentation::alert_window(&mut *self.inner.borrow_mut(), id).is_some()
    }

    /// Whether this save panel belongs to a web download.
    pub fn is_download_panel(&self, dialog: u64) -> bool {
        self.inner
            .borrow()
            .downloads
            .entries
            .values()
            .any(|e| e.dialog == Some(dialog))
    }

    /// The save panel accepted a path that already existed. Report this
    /// at acceptance, before any delayed FileDialogFinished. A missing
    /// confirmation always means exclusive creation.
    pub fn confirm_download_replacement(&self, dialog: u64, path: &Path) {
        let mut core = self.inner.borrow_mut();
        if let Some(e) = core
            .downloads
            .entries
            .values_mut()
            .find(|e| e.dialog == Some(dialog))
        {
            e.replacement = Some(path.to_owned());
        }
    }

    /// Whether the backend should keep this file dialog on screen.
    pub fn file_dialog_pending(&self, id: u64) -> bool {
        self.inner.borrow().file_dialogs.contains_key(&id)
    }
}
fn settings(c: &CoreInner, id: WidgetId) -> Rc<Settings> {
    c.handlers
        .get(&id)
        .and_then(|h| h.web.clone())
        .unwrap_or_default()
}
fn emit(core: &Core, node: NodeId, kind: NodeEventKind) {
    crate::tree::composite::host::emit(&Rc::downgrade(core), node, kind);
}

/// What an app is told of an address: no more of a data URL than its header.
fn short_url(mut url: String) -> String {
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        url.truncate(url.find(',').unwrap_or(5));
    }
    url.chars().take(2048).collect()
}

/// Tell the app of downloads that will not come. If nobody listens, or the
/// page may be of another record and so asks nobody, stderr hears of them.
pub(super) fn missed(core: &Core, id: WidgetId, mut missed: DownloadsMissed) {
    let c = core.borrow();
    if missed.count == 0 || c.window_of_widget(id).is_none() {
        return;
    }
    let cfg = settings(&c, id);
    let gated = (cfg.node).is_some_and(|node| crate::tree::composite::record::is_gated(&c, node));
    let client = cfg.node.filter(|&node| {
        c.tree.key(node).is_ok_and(|k| {
            let listen = c.tree.nodes[k].listen;
            listen.contains(EventMask::DOWNLOADS_MISSED)
        })
    });
    drop(c);
    missed.url = short_url(missed.url);
    match (client, &cfg.missed) {
        (Some(node), _) if !gated => {
            emit(core, node, NodeEventKind::DownloadsMissed(Box::new(missed)))
        }
        (None, Some(handler)) if !gated => crate::batch(|| handler(missed)),
        _ => log_missed(&missed),
    }
}

fn log_missed(missed: &DownloadsMissed) {
    #[cfg(test)]
    LOGGED.with_borrow_mut(|lines| lines.push(missed_line(missed)));
    eprintln!("{}", missed_line(missed));
}

/// Without the address, which may hold a token.
fn missed_line(missed: &DownloadsMissed) -> String {
    let count = missed.count;
    let files = if count == 1 { "download" } else { "downloads" };
    let origin = missed.origin.as_deref().unwrap_or("an unknown origin");
    let why = match missed.reason {
        DownloadsMissedReason::Limit => "refused, more at once than the web view's limit",
        DownloadsMissedReason::Dropped => {
            "never started by the web engine, which may start only the last of several at once"
        }
    };
    format!("Aluminium: {count} web {files} from {origin} {why}")
}

#[cfg(test)]
thread_local! {
    /// What was written to stderr of downloads that will not come.
    pub(crate) static LOGGED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn request(core: &Core, mut req: WebDownloadRequest) {
    let mut c = core.borrow_mut();
    let id = req.id;
    let Some(window) = c.window_of_widget(id) else {
        return;
    };
    let cfg = settings(&c, id);
    // A page that may be of another record asks nobody ([`Op::SetRecord`]).
    let gated = (cfg.node).is_some_and(|node| crate::tree::composite::record::is_gated(&c, node));
    if gated {
        c.tree.mutations.push(Mutation::AnswerWebDownload {
            id,
            download: req.download,
            answer: WebDownloadAnswer::Refuse,
        });
        return;
    }
    let d = &mut c.downloads;
    if d.next >= MAX
        || !cfg.limits.admits(
            req.trusted,
            d.entries.values().filter(|e| e.req.id == id).count(),
            d.entries.len(),
        )
        || d.entries
            .values()
            .any(|e| e.req.id == id && e.req.download == req.download)
    {
        c.tree.mutations.push(Mutation::AnswerWebDownload {
            id,
            download: req.download,
            answer: WebDownloadAnswer::Refuse,
        });
        drop(c);
        let missed = DownloadsMissed {
            reason: DownloadsMissedReason::Limit,
            count: 1,
            url: req.url,
            origin: req.origin,
            trusted: req.trusted,
        };
        return self::missed(core, id, missed);
    }
    d.next += 1;
    let download = d.next;
    req.mime = req.mime.chars().take(255).collect();
    req.size = req.size.filter(|n| *n <= MAX);
    req.name = crate::clean_file_name(&req.name, &req.mime);
    req.url = short_url(req.url);
    let client = cfg.node.filter(|&node| {
        c.tree
            .key(node)
            .is_ok_and(|k| c.tree.nodes[k].listen.contains(EventMask::DOWNLOADS))
    });
    let decision = Rc::new(Decision::default());
    c.downloads.entries.insert(
        download,
        Entry {
            req: req.clone(),
            window,
            stage: Stage::Asked,
            client,
            report: true,
            decision: decision.clone(),
            timer: None,
            dialog: None,
            replacement: None,
            confirmation: None,
            confirmed: false,
            progress: None,
        },
    );
    drop(c);
    req.download = download;
    if client.is_some() || cfg.handler.is_some() {
        let weak = Rc::downgrade(core);
        if let Ok(timer) = context::register_timer(60_000, move || {
            if let Some(c) = weak.upgrade() {
                let mut c = c.borrow_mut();
                if let Some(e) = c.downloads.entries.get_mut(&download) {
                    eprintln!(
                        "Aluminium: web download {download} has waited a minute for a decision"
                    );
                    let timer = e.timer.take();
                    c.stop_timer(timer);
                }
            }
        }) {
            timer.set_background(true);
            core.borrow_mut()
                .downloads
                .entries
                .get_mut(&download)
                .unwrap()
                .timer = Some(timer.id);
        }
    }
    if let Some(node) = client {
        let WebDownloadRequest {
            url,
            name,
            mime,
            size,
            origin,
            trusted,
            user_initiated,
            ..
        } = req;
        emit(
            core,
            node,
            NodeEventKind::DownloadRequested(Box::new(DownloadInfo {
                download,
                url,
                name,
                mime,
                size,
                origin,
                trusted,
                user_initiated,
            })),
        );
    } else if let Some(handler) = &cfg.handler {
        crate::batch(|| {
            handler(DownloadRequest {
                request: req,
                decision,
            })
        });
    } else {
        answer(core, download, DownloadAnswer::Ask { name: None });
    }
}

fn respond(c: &mut CoreInner, n: u64, answer: WebDownloadAnswer) {
    let Some(e) = c.downloads.entries.get_mut(&n) else {
        return;
    };
    if !matches!(e.stage, Stage::Asked | Stage::Panel) {
        return;
    }
    e.stage = if matches!(answer, WebDownloadAnswer::Refuse) {
        Stage::Ending
    } else {
        Stage::Running
    };
    let timer = e.timer.take();
    c.tree.mutations.push(Mutation::AnswerWebDownload {
        id: e.req.id,
        download: e.req.download,
        answer,
    });
    c.stop_timer(timer);
}

fn answer(core: &Core, n: u64, a: DownloadAnswer) {
    let mut c = core.borrow_mut();
    let Some(e) = c
        .downloads
        .entries
        .get_mut(&n)
        .filter(|e| e.stage == Stage::Asked)
    else {
        if cfg!(debug_assertions) {
            eprintln!("Aluminium: late answer for download {n}");
        }
        return;
    };
    match a {
        DownloadAnswer::Save { path, overwrite } => {
            respond(&mut c, n, WebDownloadAnswer::Save { path, overwrite })
        }
        DownloadAnswer::Refuse => respond(&mut c, n, WebDownloadAnswer::Refuse),
        DownloadAnswer::Ask { name } => {
            let name = name
                .map(|s| crate::clean_file_name(&s, &e.req.mime))
                .unwrap_or_else(|| e.req.name.clone());
            let id = e.req.id;
            let timer = e.timer.take();
            e.stage = Stage::Panel;
            c.stop_timer(timer);
            if !c.capabilities.file_dialogs {
                let export = c.capabilities.web_download_export;
                respond(
                    &mut c,
                    n,
                    if export {
                        WebDownloadAnswer::Export
                    } else {
                        WebDownloadAnswer::Refuse
                    },
                );
                return;
            }
            queue_panel(&mut c, core, id, n, name);
        }
    }
}

fn labels(words: &DownloadStrings, origin: Option<&str>) -> [String; 3] {
    let url = origin.and_then(|s| url::Url::parse(s).ok());
    if url.as_ref().is_some_and(|u| u.scheme() == "file") {
        return [
            words.file_title.clone(),
            words.file_message.clone(),
            words.file_more.clone(),
        ];
    }
    if let Some(host) = url.as_ref().and_then(|u| u.host_str()) {
        let host = crate::origin_lines("", "", host, 1, |s| s.len() <= 64).replace('\n', "");
        return [&words.title, &words.message, &words.more].map(|s| s.replace("{host}", &host));
    }
    [
        words.page_title.clone(),
        words.page_message.clone(),
        words.page_more.clone(),
    ]
}

fn queue_panel(c: &mut CoreInner, core: &Core, id: WidgetId, n: u64, name: String) {
    let cfg = settings(c, id);
    let e = &c.downloads.entries[&n];
    let window = e.window;
    let [title, message, _] = labels(&cfg.strings, e.req.origin.as_deref());
    let weak = Rc::downgrade(core);
    let mut options = FileDialogOptions::new(if e.req.trusted { String::new() } else { title })
        .default_filename(name);
    options.presentation = DialogPresentation::Sheet;
    if !e.req.trusted {
        options.message = Some(message);
    }
    let dialog = c.next_file_dialog;
    c.next_file_dialog += 1;
    c.downloads.entries.get_mut(&n).unwrap().dialog = Some(dialog);
    c.file_dialogs.insert(
        dialog,
        PendingFileDialog {
            window,
            callback: Box::new(move |paths| {
                let Some(rc) = weak.upgrade() else { return };
                let mut c = rc.borrow_mut();
                let Some(entry) = c.downloads.entries.get(&n) else {
                    return;
                };
                let a =
                    paths
                        .first()
                        .map_or(WebDownloadAnswer::Refuse, |p| WebDownloadAnswer::Save {
                            path: NativePath::from_path(p),
                            overwrite: entry.replacement.as_ref() == Some(p),
                        });
                respond(&mut c, n, a);
            }),
        },
    );
    c.tree.mutations.push(Mutation::ShowFileDialog {
        id: dialog,
        window,
        kind: FileDialogKind::Save,
        options,
    });
}

enum Admission {
    Show,
    Wait,
    Refuse,
}

/// Called only at the front of the window's file queue. Neither a queued
/// panel nor time spent waiting for an earlier sheet counts against a burst.
fn admit(c: &mut CoreInner, core: &Core, n: u64) -> Admission {
    let e = &c.downloads.entries[&n];
    if e.confirmation.is_some() {
        return Admission::Wait;
    }
    let (id, window, confirmed) = (e.req.id, e.window, e.confirmed);
    let budget = (id, e.req.trusted);
    let source = e.req.origin.clone();
    let cfg = settings(c, id);
    let now = c.downloads.now();
    let p = c.downloads.panels.entry(budget).or_default();
    if p.blocked {
        return Admission::Refuse;
    }
    let Some(max) = cfg.limits.panels else {
        return Admission::Show;
    };
    let within = cfg.limits.within;
    p.shown.retain(|(at, _)| now.saturating_sub(*at) < within);
    p.allowing.retain(|_, until| now < *until);
    // One origin reaching its limit leaves room for a second. Rotating
    // origins cannot keep opening panels without confirmation.
    let total = max.saturating_mul(2);
    let own = p.shown.iter().filter(|(_, key)| key == &source).count();
    if confirmed || (own < max && p.shown.len() < total) || p.allowing.contains_key(&source) {
        p.shown.push_back((now, source));
        if p.shown.len() > total {
            p.shown.pop_front();
        }
        return Admission::Show;
    }
    if !c.capabilities.alerts {
        return Admission::Refuse;
    }
    let [_, _, more] = labels(&cfg.strings, c.downloads.entries[&n].req.origin.as_deref());
    let alert = AlertOptions::new(more)
        .button(AlertButton::new(&cfg.strings.refuse).role(ButtonRole::Cancel))
        .button(AlertButton::new(&cfg.strings.allow));
    let weak = Rc::downgrade(core);
    let confirmation = presentation::request_tracked_alert(
        c,
        Some(window),
        alert,
        Box::new(move |a| {
            let Some(rc) = weak.upgrade() else { return };
            let mut c = rc.borrow_mut();
            let Some(e) = c.downloads.entries.get_mut(&n) else {
                return;
            };
            e.confirmation = None;
            e.confirmed = a.button == Some(1);
            let now = c.downloads.now();
            let p = c.downloads.panels.entry(budget).or_default();
            if a.button == Some(1) {
                p.allowing.insert(source, now.saturating_add(within));
            } else {
                p.blocked = true;
            }
        }),
    );
    c.downloads.entries.get_mut(&n).unwrap().confirmation = confirmation;
    Admission::Wait
}

fn dismiss_confirmation(c: &mut CoreInner, id: Option<u64>) {
    if let Some(id) = id {
        if let Some(callback) = presentation::take_alert(c, id, None, false) {
            c.presentation.park(callback);
        }
    }
}

fn cancel(c: &mut CoreInner, n: u64) {
    let Some(e) = c.downloads.entries.get_mut(&n) else {
        return;
    };
    match e.stage {
        Stage::Asked | Stage::Panel => {
            let dialog = e.dialog.take();
            let confirmation = e.confirmation.take();
            dismiss_confirmation(c, confirmation);
            if let Some(id) = dialog {
                c.file_dialogs.remove(&id);
            }
            respond(c, n, WebDownloadAnswer::Refuse);
        }
        Stage::Running => {
            e.stage = Stage::Ending;
            c.tree.mutations.push(Mutation::CancelWebDownload {
                id: e.req.id,
                download: e.req.download,
            });
        }
        Stage::Ending => {}
    }
}
pub(super) fn drain(core: &Core) {
    let ids: Vec<_> = core.borrow().downloads.entries.keys().copied().collect();
    for n in ids {
        let mut c = core.borrow_mut();
        let Some(e) = c.downloads.entries.get(&n) else {
            continue;
        };
        if !c.running() || c.window_of_widget(e.req.id).is_none() {
            continue;
        }
        let a = e.decision.answer.take();
        if e.decision.cancel.replace(false) {
            cancel(&mut c, n);
        } else if let Some(a) = a {
            drop(c);
            answer(core, n, a);
        }
    }
}
pub(super) fn op(core: &Core, op: &Op) -> bool {
    if !matches!(
        op,
        Op::AnswerDownload { .. } | Op::CancelDownload { .. } | Op::EndDownloads
    ) {
        return false;
    }
    let mut c = core.borrow_mut();
    match op {
        Op::AnswerDownload {
            id,
            download,
            answer: a,
        } => {
            if c.downloads
                .entries
                .get(download)
                .is_some_and(|e| e.client == Some(*id) && e.report)
            {
                drop(c);
                answer(core, *download, a.clone());
            }
        }
        Op::CancelDownload { id, download } => {
            if c.downloads
                .entries
                .get(download)
                .is_some_and(|e| e.client == Some(*id))
            {
                cancel(&mut c, *download)
            }
        }
        Op::EndDownloads => {
            let ids: Vec<_> = c
                .downloads
                .entries
                .iter_mut()
                .filter_map(|(&n, e)| {
                    e.client?;
                    e.report = false;
                    Some(n)
                })
                .collect();
            for n in ids {
                cancel(&mut c, n)
            }
        }
        _ => return false,
    }
    true
}
pub(super) fn unlisten(core: &Core, id: NodeId) {
    let mut c = core.borrow_mut();
    let mut ids = vec![];
    for (&n, e) in &mut c.downloads.entries {
        if e.client == Some(id) {
            e.report = false;
            if e.stage == Stage::Asked {
                ids.push(n);
            }
        }
    }
    for n in ids {
        cancel(&mut c, n)
    }
}
pub(super) fn change(core: &Core, change: WebDownloadChange) {
    let mut c = core.borrow_mut();
    let d = &mut c.downloads;
    let now = d.now();
    let Some((&n, e)) = d
        .entries
        .iter_mut()
        .find(|(_, e)| e.req.id == change.id && e.req.download == change.download)
    else {
        return;
    };
    let mut state = change.state;
    let done = if let WebDownloadState::Running { received, total } = &mut state {
        if e.stage != Stage::Running
            || e.progress
                .is_some_and(|at| now.saturating_sub(at) < Duration::from_millis(100))
        {
            return;
        }
        e.progress = Some(now);
        *received = (*received).min(MAX);
        *total = total.filter(|v| *v <= MAX);
        false
    } else {
        true
    };
    let node = e.client.filter(|_| e.report);
    let listener = if done {
        let listener = e.decision.listener.take();
        if listener.is_none() && e.client.is_none() {
            *e.decision.end.borrow_mut() = Some(state.clone());
        }
        c.remove_download(n);
        listener
    } else {
        e.decision.listener.borrow().clone()
    };
    drop(c);
    if let Some(id) = node {
        emit(
            core,
            id,
            NodeEventKind::DownloadChanged { download: n, state },
        )
    } else if let Some(f) = listener {
        crate::batch(|| f(state));
    }
}

impl CoreInner {
    fn remove_download(&mut self, n: u64) {
        if let Some(e) = self.downloads.entries.remove(&n) {
            if let Some(i) = e.dialog {
                self.file_dialogs.remove(&i);
            }
            dismiss_confirmation(self, e.confirmation);
            self.stop_timer(e.timer);
            self.presentation.park(e);
        }
    }
    pub(super) fn forget_downloads(&mut self, id: WidgetId) {
        self.downloads.reset_panels(id);
        let ids: Vec<_> = self
            .downloads
            .entries
            .iter()
            .filter_map(|(&n, e)| (e.req.id == id).then_some(n))
            .collect();
        for n in ids {
            self.remove_download(n)
        }
    }
    pub(super) fn download_batch(&mut self, core: &Core, out: &mut Vec<Mutation>) {
        // Most batches contain neither a panel nor a web view. Keep the
        // original vector in that case, including when there is no UI.
        if self.downloads.queue.is_empty()
            && self.downloads.entries.is_empty()
            && self.downloads.panels.is_empty()
            && !out
                .iter()
                .any(|m| matches!(m, Mutation::ShowFileDialog { .. }))
        {
            return;
        }
        let d = &mut self.downloads;
        let panels: HashMap<_, _> = d
            .entries
            .iter()
            .filter_map(|(&n, e)| Some((e.dialog?, n)))
            .collect();
        d.queue.extend(std::mem::take(out));
        for m in std::mem::take(&mut d.queue) {
            match &m {
                Mutation::SetProp {
                    id,
                    prop: Prop::Url(_),
                }
                | Mutation::ReloadWebView { id } => {
                    self.downloads.reset_panels(*id);
                }
                Mutation::ShowFileDialog { id, window, .. } => {
                    if !self.file_dialogs.contains_key(id) {
                        continue;
                    }
                    if let Some(&n) = panels.get(id) {
                        // The host queues the app's own dialogs. Hold back
                        // only downloads, so a burst is counted when the
                        // sheet can open. Wait for all app dialogs in this
                        // window and for downloads earlier in request order.
                        if self.file_dialogs.iter().any(|(other, dialog)| {
                            dialog.window == *window && (other < id || !panels.contains_key(other))
                        }) {
                            self.downloads.queue.push_back(m);
                            continue;
                        }
                        match admit(self, core, n) {
                            Admission::Show => {}
                            Admission::Refuse => {
                                cancel(self, n);
                                continue;
                            }
                            Admission::Wait => {
                                self.downloads.queue.push_back(m);
                                continue;
                            }
                        }
                    }
                }
                _ => {}
            }
            out.push(m);
        }
        // A confirmation or a refusal above emitted into the next batch.
        out.append(&mut self.tree.mutations);
        if self.lifecycle == super::Lifecycle::Quitting {
            for e in self.downloads.entries.values() {
                let id = e.req.id;
                let download = e.req.download;
                match e.stage {
                    Stage::Asked | Stage::Panel => out.push(Mutation::AnswerWebDownload {
                        id,
                        download,
                        answer: WebDownloadAnswer::Refuse,
                    }),
                    Stage::Running => out.push(Mutation::CancelWebDownload { id, download }),
                    Stage::Ending => {}
                }
            }
        }
    }
}
