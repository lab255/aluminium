//! What an app's messages wait for, for a backend whose engine reports
//! each navigation by number and runs one script at a time (WebView2).
//! It holds no engine object: the backend passes on what the engine
//! reports and evaluates the scripts it gets back.
//!
//! One rule holds whatever a message waited for. Each is a [`Post`],
//! stamped with the app's `Url` declaration in force when it was posted,
//! and every script is made by [`Bridge::deliver`], which refuses a post
//! of a declaration that has been replaced.

use std::collections::{HashMap, VecDeque};
use url::Url;

use crate::{dropped, Bridge, Load, Post};

/// The limits for messages a loaded page has not taken yet. It answers
/// each script, so only a page that hangs lets them pile up.
const MAX_SHOWN: usize = 65_536;
const MAX_SHOWN_BYTES: usize = 64 * 1024 * 1024;

/// How often a script goes out: once more after an error, or after the
/// process of the page that had it ended.
const TRIES: u8 = 2;

/// A navigation the host started (the app's `Url`), until the engine
/// reports it starting.
struct Request {
    id: u64,
    load: Load,
    /// The URL in canonical form (see [`canonical`]).
    url: String,
}

/// The load a waiting message is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    /// Whatever the host loads next (nothing is loading or shown yet).
    NextLoad,
    /// A host request, until its navigation starts.
    Request(u64),
    /// A navigation under way.
    Navigation(u64),
}

/// A bridge script the engine has not answered yet.
struct Evaluation {
    /// Its number: an answer for another one is out of date.
    call: u64,
    sent: Sent,
}

/// What a bridge script carries, kept until the engine says it ran.
enum Sent {
    Binding(Binding),
    Message(Post),
}

struct Binding {
    script: String,
    tries: u8,
}

/// What to do after an answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// It was for a document that is gone.
    Stale,
    /// Send the next script.
    Next,
    /// It failed: try once more after a pause. If the document or its
    /// process is going away, that event comes first.
    Later,
}

/// How a navigation ended.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Completed {
    /// Refused, superseded or in the same document: nothing changed.
    Other,
    Loaded,
    /// The load of this address failed.
    Failed(String),
}

/// A web view's document, its loads, and the messages for them.
#[derive(Default)]
pub struct Outbox {
    bridge: Bridge,
    /// The page API is in place: navigations may start.
    started: bool,
    /// What to load once `started`.
    initial: Option<(String, Load)>,
    /// The URL to go back to when the browser starts again: the app's
    /// last, or the one the page went to since.
    last_url: Option<String>,
    /// The address that failed last, which a reload loads again.
    failed_url: Option<(String, Load)>,
    /// Navigations the host started whose start has not been reported,
    /// oldest first.
    requests: VecDeque<Request>,
    next_request: u64,
    /// The navigation whose page messages wait for.
    current: Option<u64>,
    current_load: Load,
    /// The URI of `current`, which the engine may not say after commit.
    navigating_url: Option<String>,
    /// `current` has committed (its content started loading).
    committed: bool,
    /// A page with the page API is shown and loaded.
    has_page: bool,
    /// The last navigation failed and nothing has loaded since.
    failed: bool,
    /// The engine omits the source of a data document. Its committed URI,
    /// separate from a pending request and the app's latest `Url`.
    data_url: Option<String>,
    /// The navigations put to the app's policy, whose handler can itself
    /// post before the engine gets the answer. More than one only if the
    /// core could not be asked at once.
    considering: Vec<u64>,
    /// Answers the core gave while its event was being handled.
    decisions: HashMap<u64, bool>,
    /// Navigations cancelled while the core could not be asked, with
    /// their URLs: a late `allow` starts them again.
    deferred: HashMap<u64, String>,
    /// Messages waiting for a load.
    queue: Vec<(Target, Post)>,
    /// Messages for the document shown. They wait for the scripts before
    /// them and for any load that may yet replace the document.
    shown: VecDeque<Post>,
    shown_bytes: usize,
    shown_full: bool,
    /// The binding the document shown still has to get.
    binding: Option<Binding>,
    /// The script under way: one at a time, for the document shown.
    evaluating: Option<Evaluation>,
    /// A script failed and goes again after a pause: until
    /// [`resume`](Self::resume), or for another document.
    paused: bool,
}

impl Outbox {
    // -- State the backend asks about ------------------------------------

    pub fn started(&self) -> bool {
        self.started
    }

    /// Something is loading, or may be about to.
    pub fn loading(&self) -> bool {
        !self.started
            || !self.considering.is_empty()
            || self.current.is_some()
            || !self.requests.is_empty()
    }

    pub fn has_page(&self) -> bool {
        self.has_page
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// A navigation is under way and its document has not come yet.
    pub fn uncommitted(&self) -> bool {
        self.current.is_some() && !self.committed
    }

    /// The app's own `Url` is under way and has not come yet.
    pub fn declaring(&self) -> bool {
        self.uncommitted() && self.current_load == Load::Declare
    }

    /// Messages held for a load or the document shown, without the one
    /// under way.
    pub fn held(&self) -> usize {
        self.queue.len() + self.shown.len()
    }

    /// The address of the document shown, given the engine's `source`.
    pub fn document_url(&self, source: String) -> String {
        if source.is_empty() {
            return self.data_url.clone().unwrap_or_default();
        }
        source
    }

    /// Before commit a reload or a new controller must resume the host
    /// request itself. The engine may still show the previous page.
    pub fn pending_request(&self) -> Option<(String, Load)> {
        if let Some(r) = self.requests.back() {
            return Some((r.url.clone(), r.load));
        }
        if self.current.is_some() && self.current_load == Load::Declare {
            return self.last_url.clone().map(|url| (url, Load::Declare));
        }
        if self.failed {
            return self.failed_url.clone();
        }
        None
    }

    // -- The host's own loads --------------------------------------------

    /// The app's `Url`. What was posted for another one goes nowhere, so
    /// send [`rest`](Self::rest) to the page shown first. Returns whether
    /// to navigate now; before `start` it is remembered.
    pub fn declare(&mut self, url: &str) -> bool {
        self.bridge.declare(url);
        // Only the latest Url may establish a redirect destination.
        self.current_load = Load::Page;
        for earlier in &mut self.requests {
            earlier.load = Load::Page;
        }
        self.last_url = Some(url.to_owned());
        self.failed_url = None;
        // `deliver` refuses these anyway. They must not take up room.
        let before = self.held();
        let bridge = &self.bridge;
        self.queue.retain(|(_, post)| bridge.current(post));
        self.shown.retain(|post| bridge.current(post));
        self.shown_bytes = self.shown.iter().map(|p| p.text.len()).sum();
        dropped(before - self.held(), "the app declared another page");
        if !self.started {
            // A newer URL replaces one that has not started.
            self.initial = Some((url.to_owned(), Load::Declare));
            self.failed = false;
        }
        self.started
    }

    /// The page API is in place: what to load, if anything.
    pub fn start(&mut self) -> Option<(String, Load)> {
        self.started = true;
        self.initial.take()
    }

    /// Load `url` once started.
    pub fn load_first(&mut self, url: String, load: Load) {
        self.initial = Some((url, load));
    }

    /// The host asks the engine to load `url` (or to reload it): the
    /// request's id. Messages for the next load are for this one.
    pub fn request(&mut self, url: &str, load: Load) -> u64 {
        self.next_request += 1;
        let id = self.next_request;
        self.requests.push_back(Request {
            id,
            load,
            url: canonical(url),
        });
        self.retarget(Target::NextLoad, Target::Request(id));
        id
    }

    /// A load is on its way that says nothing yet about an earlier failure.
    pub fn forget_failure(&mut self) {
        self.failed = false;
    }

    /// The engine refused to start request `id` at all.
    pub fn not_started(&mut self, id: u64) {
        self.requests.retain(|r| r.id != id);
        self.drop_waiting(Target::Request(id), "could not start");
    }

    /// No page is shown; a reload loads `url`.
    pub fn fail(&mut self, url: String, load: Load) {
        self.failed = true;
        self.failed_url = Some((url, load));
    }

    pub fn take_failed_url(&mut self) -> Option<(String, Load)> {
        self.failed_url.take()
    }

    /// The host page went to `url`, for a browser that starts again (a
    /// URL the app asked for since, not started yet, still wins).
    pub fn went_to(&mut self, url: &str) {
        if self.requests.is_empty() {
            self.last_url = Some(url.to_owned());
        }
    }

    // -- Navigations the engine reports ----------------------------------

    /// Navigation `navigation` starts. `true`: it is the host's own;
    /// otherwise put it to the app and then ask [`resolve`](Self::resolve).
    pub fn starting(&mut self, navigation: u64, url: &str, redirected: bool) -> bool {
        if !redirected {
            if let Some(pos) = self.find_request(url) {
                // It retires the older requests it superseded; its
                // messages now wait for this navigation.
                let load = self.requests[pos].load;
                let request = self.retire(pos);
                self.retarget(Target::Request(request), Target::Navigation(navigation));
                self.begin(navigation, url);
                self.current_load = load;
                return true;
            }
        }
        self.consider(navigation);
        false
    }

    /// The app is asked about `navigation` (or a new window).
    pub fn consider(&mut self, navigation: u64) {
        self.considering.push(navigation);
    }

    /// The core's answer. For one that came late, the URL to start as the
    /// host's own.
    pub fn decide(&mut self, navigation: u64, allow: bool) -> Option<String> {
        let Some(url) = self.deferred.remove(&navigation) else {
            self.decisions.insert(navigation, allow);
            return None;
        };
        self.apply_policy(navigation, allow, true);
        allow.then_some(url)
    }

    /// The app has been asked about `navigation` to `url`: its answer.
    /// `None`: the core could not be asked now. Cancel the navigation;
    /// [`decide`](Self::decide) says later whether to start it again. An
    /// allowed new window loads in place, as the host's own.
    pub fn resolve(&mut self, navigation: u64, url: &str, new_window: bool) -> Option<bool> {
        let decision = self.decisions.remove(&navigation);
        match decision {
            Some(allow) => {
                self.apply_policy(navigation, allow, new_window);
                if allow && !new_window {
                    self.begin(navigation, url);
                }
            }
            None => {
                self.deferred.insert(navigation, url.to_owned());
            }
        }
        decision
    }

    /// `restart`: an allowed one starts again as the host's own.
    fn apply_policy(&mut self, navigation: u64, allow: bool, restart: bool) {
        self.considering.retain(|n| *n != navigation);
        let target = Target::Navigation(navigation);
        if !allow {
            if self.current == Some(navigation) {
                // A redirect of the load under way: that load ends here.
                self.drop_waiting(target, "was refused");
            } else if self.has_page && !self.loading() {
                // The page stays, and may hear why.
                let posts = self.take(target);
                self.show(posts);
            } else {
                self.retarget(target, self.target());
            }
        } else if restart {
            // `request` attaches these to the replacement.
            self.retarget(target, Target::NextLoad);
        }
    }

    /// A navigation the host started or allowed is under way: messages now
    /// wait for its page.
    fn begin(&mut self, navigation: u64, url: &str) {
        // The navigation ID stays the same through server redirects.
        if self.current != Some(navigation) {
            self.current_load = Load::Page;
        }
        self.current = Some(navigation);
        self.committed = false;
        self.failed = false;
        self.navigating_url = Some(url.to_owned());
    }

    /// The content of `navigation` starts loading: the address of the new
    /// document, unless it is the engine's error page.
    pub fn commit(&mut self, navigation: u64, error_page: bool, source: String) -> Option<String> {
        // A new document replaces the page: none is ready until it loads.
        self.has_page = false;
        if self.current == Some(navigation) {
            self.committed = true;
        } else if error_page {
            // The engine's own page after the page's process ended, which
            // may arrive before that event: the page is to come back.
            self.process_ended();
            return None;
        }
        self.clear_document();
        if error_page || self.current != Some(navigation) {
            return None;
        }
        // Only the URI of this navigation can fill in the missing source.
        // A page load still commits as Load::Page.
        self.data_url = self
            .navigating_url
            .as_ref()
            .filter(|url| {
                url.get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
            })
            .cloned();
        let url = self.document_url(source);
        let load = std::mem::replace(&mut self.current_load, Load::Restore);
        let script = self.bridge.commit(&url, load);
        self.bind(script);
        Some(url)
    }

    /// The document shown now has address `url` (a new fragment, or the
    /// history API). A host request for it ends here. What waited for it
    /// goes to the document once no other navigation is pending.
    pub fn moved(&mut self, url: &str) {
        let Some(pos) = self.find_request(url) else {
            return;
        };
        let request = self.retire(pos);
        let mut posts = self.take(Target::Request(request));
        if !self.loading() {
            posts.extend(self.take(Target::NextLoad));
        }
        self.show(posts);
    }

    /// `navigation` ended.
    pub fn completed(&mut self, navigation: u64, success: bool) -> Completed {
        let target = Target::Navigation(navigation);
        if self.current != Some(navigation) {
            // The page shown is unchanged, and messages that waited for a
            // superseded load go nowhere. One cancelled only until the app
            // answers keeps its own.
            if !self.deferred.contains_key(&navigation) {
                self.drop_waiting(target, "was superseded");
            }
            return Completed::Other;
        }
        self.current = None;
        let url = self.navigating_url.take().unwrap_or_default();
        if success {
            self.has_page = true;
            self.failed = false;
            self.failed_url = None;
            // Some may already be here, posted for a fragment of the page.
            let mut posts = self.take(target);
            posts.extend(self.take_shown());
            posts.sort_by_key(|p| p.order);
            let (binding, ready) = self.bridge.finish_posts(posts);
            if let Some(binding) = binding {
                self.bind(binding);
            }
            self.show(ready);
            return Completed::Loaded;
        }
        // Failed after it committed: no page of ours is shown (an error
        // page loaded instead). Failed before (refused, cancelled,
        // unreachable without an error page): the old page may remain
        // visible. Delivery checks the current declaration.
        if self.committed {
            self.has_page = false;
        }
        self.drop_waiting(target, "failed");
        self.failed = true;
        Completed::Failed(url)
    }

    /// The load of `url` failed for a reason a reload may cure: that
    /// reload is for `url`. If the page tried to reload itself and its
    /// document (at the engine's `source`) is still there, a reload is for
    /// that document, with the access it has.
    pub fn may_reload(&mut self, url: String, source: String) {
        let shown = self.has_page && canonical(&self.document_url(source)) == canonical(&url);
        self.failed_url =
            (self.current_load != Load::Page || !shown).then_some((url, self.current_load));
    }

    // -- The page's process ----------------------------------------------

    /// The process of the document shown ended. What it did not take waits
    /// for the page to come back, unless another page is to come instead.
    pub fn process_ended(&mut self) {
        self.has_page = false;
        self.bridge.clear();
        self.unsend();
        self.binding = None;
        self.paused = false;
        let posts = self.take_shown();
        if self.pending_request().is_some() {
            dropped(posts.len(), "another page replaces the one that ended");
            return;
        }
        // They wait for a load from here on, so the limits apply.
        for post in posts {
            if self.has_room(&post.text) {
                self.queue.push((Target::NextLoad, post));
            }
        }
        self.queue.sort_by_key(|(_, p)| p.order);
    }

    /// Back to before the engine was there, keeping what the app asked
    /// for: its URL, and the messages waiting for the load it starts again
    /// with (the newest the host asked for, else a navigation that had
    /// committed, else the next): messages for a load that will not come
    /// are dropped, never handed to another document.
    pub fn restart(&mut self) {
        let resumed = match (self.requests.back(), self.current) {
            (Some(request), _) => Target::Request(request.id),
            (None, Some(navigation)) if self.committed || self.current_load == Load::Declare => {
                Target::Navigation(navigation)
            }
            _ => Target::NextLoad,
        };
        self.process_ended();
        let before = self.queue.len();
        self.queue
            .retain(|(target, _)| *target == resumed || *target == Target::NextLoad);
        dropped(before - self.queue.len(), "the web view starts again");
        for (target, _) in &mut self.queue {
            *target = Target::NextLoad;
        }
        if self.initial.is_none() {
            self.initial = self
                .pending_request()
                .or_else(|| Some((self.last_url.clone()?, Load::Restore)));
        }
        self.started = false;
        self.data_url = None;
        self.considering.clear();
        self.requests.clear();
        self.current = None;
        self.committed = false;
        self.decisions.clear();
        self.deferred.clear();
    }

    /// The view gives up starting: it holds nothing. The address a reload
    /// loads.
    pub fn give_up(&mut self) -> String {
        let (url, load) = self
            .initial
            .clone()
            .or_else(|| Some((self.last_url.clone()?, Load::Restore)))
            .unwrap_or_default();
        self.fail(url.clone(), load);
        dropped(self.held(), "the web view gave up");
        self.queue.clear();
        self.take_shown();
        url
    }

    // -- Messages --------------------------------------------------------

    /// The app posts `text`. `false`: it was dropped.
    pub fn post(&mut self, text: String) -> bool {
        if self.has_page && !self.loading() {
            let full = !self.shown.is_empty()
                && (self.shown.len() >= MAX_SHOWN
                    || self.shown_bytes + text.len() > MAX_SHOWN_BYTES);
            if full {
                if !std::mem::replace(&mut self.shown_full, true) {
                    eprintln!("aluminium: web message dropped (the page does not respond)");
                }
                return false;
            }
            let post = self.bridge.post(text);
            self.show(vec![post]);
            return true;
        }
        if !self.loading() && self.failed {
            eprintln!("aluminium: web message dropped (the web view shows no page)");
            return false;
        }
        if !self.has_room(&text) {
            return false;
        }
        let post = self.bridge.post(text);
        self.queue.push((self.target(), post));
        true
    }

    /// A message the engine received from the main frame's page at `uri`.
    pub fn incoming<'a>(&mut self, uri: &str, text: &'a str) -> Option<&'a str> {
        if text.is_empty() && self.uncommitted() {
            return None;
        }
        // WebMessageReceived reports about:blank for a data document. The
        // bridge must already hold a grant for that exact commit. Incoming
        // messages must also carry its fresh document key.
        let sender = self.bridge.matches_url(uri)
            || (uri == "about:blank"
                && self
                    .data_url
                    .as_deref()
                    .is_some_and(|url| self.bridge.matches_url(url)));
        match self.bridge.incoming(sender, text)? {
            crate::Incoming::Bind(script) => {
                self.bind(script);
                None
            }
            crate::Incoming::Message(message) => Some(message),
        }
    }

    /// The next script for the document shown, if one may go now, with the
    /// number to pass to [`answered`](Self::answered). The engine need not
    /// run scripts in order, so there is one at a time. Each checks the
    /// document's key itself: it does nothing in another document that is
    /// there by the time it runs.
    pub fn next_script(&mut self) -> Option<(u64, String)> {
        if self.evaluating.is_some()
            || self.paused
            || !self.considering.is_empty()
            || !self.requests.is_empty()
        {
            return None;
        }
        // The page can send before it finishes loading. It receives only
        // after completion, and never during another navigation.
        if self.uncommitted() {
            return None;
        }
        let (script, sent) = if let Some(mut binding) = self.binding.take() {
            binding.tries += 1;
            (binding.script.clone(), Sent::Binding(binding))
        } else if self.loading() || !self.has_page {
            return None;
        } else {
            let (script, post) = self.next_message()?;
            (script, Sent::Message(post))
        };
        let call = next_call();
        self.evaluating = Some(Evaluation { call, sent });
        Some((call, script))
    }

    /// The engine answered script `call`: it ran (even if it threw), or it
    /// failed. After [`Answer::Later`] nothing goes, whatever happens in
    /// the meantime, until [`resume`](Self::resume): a second try at once
    /// would likely fail too, and be the last.
    pub fn answered(&mut self, call: u64, ran: bool) -> Answer {
        if self.evaluating.as_ref().map(|e| e.call) != Some(call) {
            return Answer::Stale;
        }
        if ran {
            self.evaluating = None;
        } else if self.unsend() {
            self.paused = true;
            return Answer::Later;
        }
        Answer::Next
    }

    /// The pause after a script that failed is over.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Everything the document shown still has to get, as one script,
    /// before the app itself loads something else: posts made before a new
    /// `Url` or a reload go to the page they were made for. One script
    /// keeps their order. It cannot wait for the answer to the one under
    /// way, or a page that hangs would hold up the load; that one is not
    /// sent again then, as it would come after these.
    pub fn rest(&mut self) -> Option<String> {
        if self.loading() || !self.has_page {
            return None;
        }
        let mut scripts: Vec<String> = self.binding.take().map(|b| b.script).into_iter().collect();
        while let Some((script, _)) = self.next_message() {
            // As in scripts of their own, one that throws stops no other.
            scripts.push(format!("try {{ {script} }} catch {{}}"));
        }
        if scripts.is_empty() {
            return None;
        }
        if let Some(Evaluation {
            sent: Sent::Message(post),
            ..
        }) = &mut self.evaluating
        {
            post.tries = TRIES;
        }
        Some(scripts.join("\n"))
    }

    // -- Queues ----------------------------------------------------------

    /// The script for the next message the document shown may have. The
    /// others are dropped.
    fn next_message(&mut self) -> Option<(String, Post)> {
        while let Some(mut post) = self.shown.pop_front() {
            self.shown_bytes -= post.text.len();
            self.shown_full = false;
            if let Some(script) = self.bridge.deliver(&post) {
                post.tries += 1;
                return Some((script, post));
            }
        }
        None
    }

    /// Put back what the script under way carries, for one more try.
    fn unsend(&mut self) -> bool {
        match self.evaluating.take().map(|e| e.sent) {
            Some(Sent::Message(post)) if post.tries < TRIES => {
                self.shown_bytes += post.text.len();
                self.shown.push_front(post);
                true
            }
            Some(Sent::Binding(binding)) if binding.tries < TRIES => {
                // A newer binding is the one that counts.
                self.binding.get_or_insert(binding);
                true
            }
            Some(Sent::Message(_)) => {
                dropped(1, "the page did not take it twice");
                false
            }
            Some(Sent::Binding(_)) | None => false,
        }
    }

    fn bind(&mut self, script: String) {
        self.binding = Some(Binding { script, tries: 0 });
    }

    /// `posts` are for the document shown.
    fn show(&mut self, mut posts: Vec<Post>) {
        posts.sort_by_key(|p| p.order);
        let last = self.shown.back().map_or(0, |p| p.order);
        let in_order = posts.first().is_none_or(|p| p.order > last);
        self.shown_bytes += posts.iter().map(|p| p.text.len()).sum::<usize>();
        self.shown.extend(posts);
        if !in_order {
            self.shown.make_contiguous().sort_by_key(|p| p.order);
        }
    }

    fn take_shown(&mut self) -> Vec<Post> {
        self.shown_bytes = 0;
        self.shown_full = false;
        std::mem::take(&mut self.shown).into()
    }

    /// Another document replaces the one shown: its messages go nowhere.
    fn clear_document(&mut self) {
        self.bridge.clear();
        self.binding = None;
        self.evaluating = None;
        self.paused = false;
        self.data_url = None;
        dropped(self.take_shown().len(), "the page was replaced");
    }

    /// Whether `text` can wait for a load along with the others.
    fn has_room(&self, text: &str) -> bool {
        let waiting = self.queue.iter().map(|(_, post)| post);
        self.bridge.has_room(waiting, text)
    }

    /// The load a message posted now waits for.
    fn target(&self) -> Target {
        if let Some(request) = self.requests.back() {
            Target::Request(request.id)
        } else if let Some(navigation) = self.considering.last().copied().or(self.current) {
            Target::Navigation(navigation)
        } else {
            Target::NextLoad
        }
    }

    /// Take the messages waiting for `target`, in order.
    fn take(&mut self, target: Target) -> Vec<Post> {
        let (taken, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition::<Vec<_>, _>(|(t, _)| *t == target);
        self.queue = kept;
        taken.into_iter().map(|(_, p)| p).collect()
    }

    /// Drop the messages waiting for `target`: its load will not happen.
    fn drop_waiting(&mut self, target: Target, why: &str) {
        let count = self.take(target).len();
        dropped(count, &format!("their load {why}"));
    }

    /// Point the messages waiting for `from` at `to`.
    fn retarget(&mut self, from: Target, to: Target) {
        for (t, _) in &mut self.queue {
            if *t == from {
                *t = to;
            }
        }
    }

    /// Retire host requests up to and including the one at `pos`: the
    /// older ones were superseded and their messages are dropped. Returns
    /// the retired request's id.
    fn retire(&mut self, pos: usize) -> u64 {
        let retired: Vec<Request> = self.requests.drain(..=pos).collect();
        let (last, older) = retired.split_last().expect("pos is in range");
        for request in older {
            self.drop_waiting(Target::Request(request.id), "was superseded");
        }
        last.id
    }

    /// The pending host request for `url` (as the engine reports it).
    fn find_request(&self, url: &str) -> Option<usize> {
        let wanted = canonical(url);
        self.requests.iter().position(|r| r.url == wanted)
    }
}

/// A number for a script, unique in the process.
fn next_call() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The comparable form of a URL: its WHATWG serialisation, as a browser
/// writes it (scheme and host lowercased, IDNA, default port dropped, dot
/// segments resolved, an empty path as `/`, percent-encoding normalised).
/// Text that does not parse compares as itself.
pub fn canonical(url: &str) -> String {
    let url = url.trim();
    Url::parse(url).map_or_else(|_| url.to_owned(), String::from)
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;
