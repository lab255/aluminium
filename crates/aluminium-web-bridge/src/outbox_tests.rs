use super::*;
use std::collections::{BTreeSet, HashSet};

const A: &str = "https://a.test/";
const B: &str = "https://b.test/";

/// A view showing the loaded page the app declared.
fn shown(url: &str) -> Outbox {
    let mut o = Outbox::default();
    o.declare(url);
    let (url, load) = o.start().unwrap();
    o.request(&url, load);
    load_page(&mut o, 1, &url);
    while let Some((call, _)) = o.next_script() {
        assert_eq!(o.answered(call, true), Answer::Next);
    }
    o
}

fn load_page(o: &mut Outbox, navigation: u64, url: &str) {
    assert!(o.starting(navigation, url, false));
    assert!(o.commit(navigation, false, url.into()).is_some());
    assert_eq!(o.completed(navigation, true), Completed::Loaded);
}

/// The app's `Url`, as the backend applies it.
fn go(o: &mut Outbox, url: &str) -> Option<String> {
    let rest = o.rest();
    if o.declare(url) {
        o.request(url, Load::Declare);
    }
    rest
}

/// The app's messages in `script`, which each test spells `<...>`.
fn texts(script: &str) -> Vec<String> {
    script
        .split('<')
        .skip(1)
        .map(|s| s.split('>').next().unwrap().to_owned())
        .collect()
}

/// Every message the document shown gets now, all scripts running.
fn drain(o: &mut Outbox) -> Vec<String> {
    let mut got = Vec::new();
    while let Some((call, script)) = o.next_script() {
        got.extend(texts(&script));
        assert_eq!(o.answered(call, true), Answer::Next);
    }
    got
}

fn post(o: &mut Outbox, text: &str) {
    assert!(o.post(format!("<{text}>")));
}

#[test]
fn scripts_go_one_at_a_time_and_wait_for_other_loads() {
    let mut o = shown(A);
    post(&mut o, "one");
    post(&mut o, "two");
    o.consider(5);
    assert!(o.next_script().is_none(), "the app is deciding");
    o.decide(5, true);
    assert_eq!(o.resolve(5, "https://c.test/", false), Some(true));
    assert!(o.next_script().is_none(), "another page is loading");
    o.completed(5, false);
    let (call, script) = o.next_script().unwrap();
    assert!(script.contains("__aluminiumDocument ===") && script.contains("<one>"));
    assert!(o.next_script().is_none(), "the first has not run");
    assert_eq!(o.answered(call + 1000, true), Answer::Stale);
    // It did not run: it comes first again, once, and after a pause that
    // nothing in this page cuts short.
    assert_eq!(o.answered(call, false), Answer::Later);
    post(&mut o, "three");
    o.incoming(A, "");
    o.moved("https://a.test/#x");
    o.consider(6);
    o.decide(6, false);
    o.resolve(6, "https://c.test/", false);
    assert!(o.next_script().is_none(), "the pause");
    o.resume();
    let (call, script) = o.next_script().unwrap();
    assert!(script.contains("__aluminiumBind"));
    assert_eq!(o.answered(call, true), Answer::Next);
    let (call, script) = o.next_script().unwrap();
    assert_eq!(texts(&script), ["one"]);
    assert_eq!(o.answered(call, false), Answer::Next, "given up");
    assert_eq!(drain(&mut o), ["two", "three"]);
    // Another document does not wait for the last one's pause.
    post(&mut o, "four");
    let (call, _) = o.next_script().unwrap();
    assert_eq!(o.answered(call, false), Answer::Later);
    go(&mut o, "https://a.test/2");
    load_page(&mut o, 7, "https://a.test/2");
    assert!(o.next_script().is_some());
}

#[test]
fn a_post_from_the_policy_follows_the_answer() {
    // Refused: the page stays and may hear why.
    let mut o = shown(A);
    assert!(!o.starting(5, "https://c.test/", false));
    post(&mut o, "refused");
    o.decide(5, false);
    assert_eq!(o.resolve(5, "https://c.test/", false), Some(false));
    assert_eq!(o.completed(5, false), Completed::Other);
    assert_eq!(drain(&mut o), ["refused"]);
    // A refused redirect ends the app's load: not for the old page.
    go(&mut o, "https://a.test/2");
    assert!(o.starting(6, "https://a.test/2", false));
    post(&mut o, "for 2");
    assert!(!o.starting(6, B, true));
    o.decide(6, false);
    assert_eq!(o.resolve(6, B, false), Some(false));
    o.completed(6, false);
    assert!(drain(&mut o).is_empty());
    assert_eq!(o.held(), 0);
}

#[test]
fn a_late_answer_keeps_the_policys_posts() {
    let mut o = shown(A);
    assert!(!o.starting(5, "https://a.test/2", false));
    post(&mut o, "asked");
    assert_eq!(o.resolve(5, "https://a.test/2", false), None);
    assert_eq!(o.completed(5, false), Completed::Other);
    let url = o.decide(5, true).unwrap();
    o.request(&url, Load::Page);
    load_page(&mut o, 6, &url);
    assert_eq!(drain(&mut o), ["asked"]);
}

/// `on_navigation` posts, sets another `Url` and refuses: the message was
/// for the page shown then. One posted after the new `Url` arrives there.
#[test]
fn a_new_url_in_the_policy_takes_no_earlier_post_along() {
    for new_window in [false, true] {
        let mut o = shown(A);
        if new_window {
            o.consider(1 << 63);
        } else {
            assert!(!o.starting(1 << 63, "https://c.test/", false));
        }
        post(&mut o, "for a");
        assert_eq!(go(&mut o, B), None);
        post(&mut o, "for b");
        o.decide(1 << 63, false);
        assert_eq!(
            o.resolve(1 << 63, "https://c.test/", new_window),
            Some(false)
        );
        assert!(o.next_script().is_none());
        load_page(&mut o, 7, B);
        assert_eq!(drain(&mut o), ["for b"], "new window: {new_window}");
    }
}

#[test]
fn messages_for_a_page_and_its_fragment_keep_their_order() {
    let mut o = shown(A);
    go(&mut o, "https://a.test/2");
    assert!(o.starting(5, "https://a.test/2", false));
    post(&mut o, "page");
    o.commit(5, false, "https://a.test/2".into());
    go(&mut o, "https://a.test/2#x");
    post(&mut o, "fragment");
    o.moved("https://a.test/2#x");
    post(&mut o, "later");
    assert!(drain(&mut o).is_empty(), "still loading");
    o.completed(5, true);
    assert_eq!(drain(&mut o), ["page", "fragment", "later"]);
}

#[test]
fn a_fragment_does_not_deliver_under_another_load() {
    let mut o = shown(A);
    assert!(!o.starting(5, B, false));
    o.decide(5, true);
    assert_eq!(o.resolve(5, B, false), Some(true));
    go(&mut o, "https://a.test/#x");
    post(&mut o, "fragment");
    o.moved("https://a.test/#x");
    assert!(o.next_script().is_none(), "B may commit at any moment");
    o.commit(5, false, B.into());
    o.completed(5, true);
    assert!(drain(&mut o).is_empty());
}

#[test]
fn posts_before_a_new_url_go_to_the_page_shown_in_order() {
    let mut o = shown(A);
    for text in ["one", "two", "three"] {
        post(&mut o, text);
    }
    let rest = go(&mut o, B).unwrap();
    assert_eq!(texts(&rest), ["one", "two", "three"]);
    post(&mut o, "four");
    load_page(&mut o, 7, B);
    assert_eq!(drain(&mut o), ["four"]);
}

/// The page's process ends, or the engine's (`restart`), or the engine's
/// error page comes before the news of it. What was not taken waits for
/// the page, and never for another site.
#[test]
fn what_a_page_had_not_taken_waits_for_it_and_for_no_other() {
    for how in ["process", "engine", "error page first"] {
        let end = |o: &mut Outbox| match how {
            "process" => o.process_ended(),
            "engine" => o.restart(),
            _ => {
                o.commit(99, true, String::new());
                o.process_ended();
            }
        };
        let reload = |o: &mut Outbox, url: &str| {
            if !o.started() {
                let (first, load) = o.start().unwrap();
                assert_eq!(first, url);
                o.request(&first, load);
            } else if !o.loading() {
                o.request(url, Load::Restore);
            }
            load_page(o, 7, url);
        };
        let crashed = || {
            let mut o = shown(A);
            post(&mut o, "under way");
            post(&mut o, "next");
            assert!(o.next_script().is_some());
            end(&mut o);
            assert!(o.next_script().is_none());
            assert_eq!(o.held(), 2, "{how}");
            o
        };
        let mut o = crashed();
        reload(&mut o, A);
        assert_eq!(drain(&mut o), ["under way", "next"], "{how}");

        let mut o = crashed();
        assert_eq!(go(&mut o, B), None);
        assert_eq!(o.held(), 0, "{how}: they must not take up room");
        post(&mut o, "for b");
        reload(&mut o, B);
        assert_eq!(drain(&mut o), ["for b"], "{how}");
    }
}

#[test]
fn a_message_that_ends_the_page_goes_out_twice_at_most() {
    let mut o = shown(A);
    post(&mut o, "poison");
    post(&mut o, "next");
    for (sent, navigation) in (10..20).enumerate() {
        let mut script = o.next_script();
        while let Some((call, text)) = &script {
            if !texts(text).is_empty() {
                break;
            }
            o.answered(*call, true);
            script = o.next_script();
        }
        let got = texts(&script.unwrap().1);
        if got == ["next"] {
            assert_eq!(sent, 2);
            return;
        }
        assert_eq!(got, ["poison"]);
        o.process_ended();
        o.request(A, Load::Restore);
        load_page(&mut o, navigation, A);
    }
    panic!("the next message never went");
}

#[test]
fn the_limits_apply_to_what_waits_for_a_load() {
    let mut o = shown(A);
    for n in 0..1100 {
        post(&mut o, &n.to_string());
    }
    assert_eq!(o.held(), 1100, "a loaded page takes more");
    o.process_ended();
    assert_eq!(o.held(), 1024);
    assert!(!o.post("<over>".into()));
    o.request(A, Load::Restore);
    load_page(&mut o, 7, A);
    let got = drain(&mut o);
    assert_eq!((got.len(), got[0].as_str()), (1024, "0"));
}

#[test]
fn a_page_that_does_not_answer_has_a_high_limit() {
    let mut o = shown(A);
    // One of any size goes to a page that has taken the others.
    let large = "x".repeat(MAX_SHOWN_BYTES + 1);
    assert!(o.post(large));
    assert!(!o.post(String::new()) && !o.post(String::new()));
    let (call, _) = o.next_script().unwrap();
    for _ in 0..MAX_SHOWN {
        assert!(o.post(String::new()));
    }
    assert!(!o.post(String::new()));
    o.answered(call, true);
    assert!(o.next_script().is_some());
    assert!(o.post(String::new()));
}

/// The engine refuses a page's reload of its own `data:` address. The
/// document stays with its access, and so does the app's reload of it.
#[test]
fn a_page_reload_that_never_loads_ends_no_access() {
    let data = "data:text/html,hello";
    let mut o = shown(data);
    assert!(!o.starting(5, data, false));
    o.decide(5, true);
    o.resolve(5, data, false);
    assert_eq!(o.completed(5, false), Completed::Failed(data.into()));
    o.may_reload(data.into(), String::new());
    post(&mut o, "still here");
    assert_eq!(drain(&mut o), ["still here"]);
    assert!(o.pending_request().is_none() && o.take_failed_url().is_none());
    o.request(data, Load::Restore);
    load_page(&mut o, 6, data);
    post(&mut o, "reloaded");
    assert_eq!(drain(&mut o), ["reloaded"]);
    // One that loads ends it, for the app's reload too.
    assert!(!o.starting(7, data, false));
    o.decide(7, true);
    o.resolve(7, data, false);
    o.commit(7, false, String::new());
    o.completed(7, true);
    o.request(data, Load::Restore);
    load_page(&mut o, 8, data);
    post(&mut o, "ended");
    assert!(drain(&mut o).is_empty());
}

/// A load that ends without a document (a 204, a download, a stop) leaves
/// the page before it, which is no longer the one the app declared.
#[test]
fn a_load_without_a_document_does_not_hold_up_the_next_messages() {
    let mut o = shown(A);
    go(&mut o, B);
    assert!(o.starting(5, B, false));
    post(&mut o, "waiting");
    assert_eq!(o.completed(5, false), Completed::Failed(B.into()));
    assert!(!o.loading());
    post(&mut o, "after");
    assert!(drain(&mut o).is_empty());
    go(&mut o, A);
    post(&mut o, "for a");
    load_page(&mut o, 6, A);
    assert_eq!(drain(&mut o), ["for a"]);
}

/// Starting again, a view keeps only the messages for the load it starts
/// with: the newest the host asked for (or a navigation that had
/// committed).
#[test]
fn a_view_that_starts_again_keeps_only_the_messages_for_its_page() {
    let mut o = shown(A);
    go(&mut o, "https://a.test/1");
    post(&mut o, "for 1");
    go(&mut o, "https://a.test/2");
    post(&mut o, "for 2");
    o.restart();
    assert_eq!(o.start().unwrap().0, "https://a.test/2");
    o.request("https://a.test/2", Load::Declare);
    load_page(&mut o, 7, "https://a.test/2");
    assert_eq!(drain(&mut o), ["for 2"]);

    // No request pending: a committed navigation is what comes back.
    for committed in [true, false] {
        let mut o = shown(A);
        let next = "https://a.test/next";
        assert!(!o.starting(9, next, false));
        o.decide(9, true);
        o.resolve(9, next, false);
        post(&mut o, "for the next page");
        if committed {
            o.commit(9, false, next.into());
            o.went_to(next);
        }
        o.restart();
        assert_eq!(o.held(), usize::from(committed));
        let back = o.start().unwrap().0;
        assert_eq!(back, if committed { next } else { A });
    }
}

// ---------------------------------------------------------------------------
// Any order of events
// ---------------------------------------------------------------------------

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

const PAGES: [&str; 17] = [
    "https://a.test/",
    "https://a.test/#x",
    "https://a.test/2",
    "https://b.test/",
    "https://b.test/2",
    "https://www.b.test/",
    "file:///page.html",
    "file:///page.html#x",
    "file:///other.html",
    "data:text/html,hello",
    "file:///page.html?u=1",
    "file:///page.html?u=2",
    "about:blank",
    "http://b.test/",
    "https://a.test:8443/",
    "https://a.test:443/3",
    // No page: the engine refuses to load it at all.
    "not a URL",
];

/// What the start script compares: a page's origin, or its own address.
fn address(url: &str) -> String {
    let Ok(url) = Url::parse(url) else {
        return url.to_owned();
    };
    match url.origin() {
        origin if origin.is_tuple() => origin.ascii_serialization(),
        _ => url.as_str().split('#').next().unwrap().to_owned(),
    }
}

/// What a page's messages are kept to: the same, but that a local file may
/// change its own query.
fn site(url: &str) -> String {
    let address = address(url);
    match address.split_once('?') {
        Some((file, _)) if file.starts_with("file:") => file.to_owned(),
        _ => address,
    }
}

/// Whether the app's load of a page at `from` may be redirected to `to`
/// without losing its messages.
fn may_move(from: &str, to: &str) -> bool {
    let bare = |site: &str| site.replace("://www.", "://");
    let (from, to) = (bare(from), bare(to));
    from == to || from.replace("http://", "https://") == to
}

/// What may end a message that no page got.
enum Loss {
    Never,
    /// These, whichever of them it does end.
    Of(Vec<usize>),
    /// What waited for a load: that load came to nothing, or the app
    /// asked for another page.
    Any,
}

/// A document as the start script makes it: it takes a key only for its
/// own address, and messages only with that key.
struct Page {
    url: String,
    key: Option<String>,
    /// It is of the site the app had declared when it came.
    own: bool,
    last: u64,
}

struct Navigation {
    id: u64,
    url: String,
    committed: bool,
}

fn numbers<'a>(posts: impl IntoIterator<Item = &'a Post>) -> Vec<usize> {
    let texts = posts.into_iter().flat_map(|p| texts(&p.text));
    texts.map(|t| t.parse().unwrap()).collect()
}

/// An engine that does everything WebView2 may, in any order.
struct Model {
    random: Random,
    /// Nothing goes wrong any more (see `settle`).
    calm: bool,
    outbox: Outbox,
    page: Option<Page>,
    /// Loads the host asked for that have not started. A reload makes a new
    /// document even where only the fragment is another.
    asked: VecDeque<(String, Load)>,
    under_way: Option<Navigation>,
    next_navigation: u64,
    /// Navigations cancelled until the app answers.
    unanswered: Vec<u64>,
    /// Scripts on their way: the number to answer to, if any.
    scripts: VecDeque<(Option<u64>, String)>,
    /// Answers of a process that has ended, not received yet.
    late: Vec<u64>,
    /// The policy is being asked: how deep.
    asking: usize,
    /// The app's `Url`, and how many times it went to another site.
    declared: (String, usize),
    /// For each message, the site it was posted for and that count.
    posted: Vec<(String, usize)>,
    times: Vec<u8>,
    /// Those a later script overtook in the engine.
    overtaken: HashSet<usize>,
    /// Those no page got, and that nothing ended either.
    open: BTreeSet<usize>,
    delivered: usize,
    /// What happened, for a failure's message.
    history: Vec<String>,
}

impl Model {
    fn new(seed: u64) -> Model {
        let mut model = Model {
            random: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            calm: false,
            outbox: Outbox::default(),
            page: None,
            asked: VecDeque::new(),
            under_way: None,
            next_navigation: 1,
            unanswered: Vec::new(),
            scripts: VecDeque::new(),
            late: Vec::new(),
            asking: 0,
            declared: (PAGES[0].into(), 0),
            posted: Vec::new(),
            times: Vec::new(),
            overtaken: HashSet::new(),
            open: BTreeSet::new(),
            delivered: 0,
            history: Vec::new(),
        };
        model.outbox.declare(PAGES[0]);
        model
    }

    /// An address a page can go to: not the last, which is none.
    fn elsewhere(&mut self) -> String {
        PAGES[self.random.below(PAGES.len() as u64 - 1) as usize].into()
    }

    fn any_page(&mut self) -> String {
        PAGES[self.random.below(PAGES.len() as u64) as usize].into()
    }

    /// The messages the outbox holds, or has under way.
    fn held(&self) -> HashSet<usize> {
        let o = &self.outbox;
        let sent = o.evaluating.iter().filter_map(|e| match &e.sent {
            Sent::Message(post) => Some(post),
            Sent::Binding(_) => None,
        });
        let queued = o.queue.iter().map(|(_, post)| post);
        queued
            .chain(&o.shown)
            .chain(&o.bridge.waiting)
            .chain(sent)
            .flat_map(|post| texts(&post.text))
            .chain(self.scripts.iter().flat_map(|(_, s)| texts(s)))
            .map(|text| text.parse().unwrap())
            .collect()
    }

    /// Every message no page got is still somewhere, or `loss` ended it.
    #[track_caller]
    fn account(&mut self, loss: Loss) {
        let held = self.held();
        let gone: Vec<usize> = self
            .open
            .difference(&held.into_iter().collect())
            .copied()
            .collect();
        for n in gone {
            // One of a declaration since replaced may not go anywhere: it
            // ends whenever the outbox comes across it.
            let replaced = self.posted[n].1 != self.declared.1;
            let excused = replaced
                || match &loss {
                    Loss::Never => false,
                    Loss::Of(these) => these.contains(&n),
                    Loss::Any => true,
                };
            assert!(
                excused,
                "message {n} of {:?} is lost, now {:?}, at {:?}, after {:#?}",
                self.posted[n],
                self.declared,
                self.page.as_ref().map(|p| &p.url),
                &self.history[self.history.len().saturating_sub(70)..]
            );
            self.open.remove(&n);
        }
    }

    /// The document shown may not have the app's messages: it is another
    /// site's, or was when it came, or a local one the app did not load.
    fn stranger(&self) -> bool {
        let Some(page) = &self.page else {
            return true;
        };
        let same = site(&page.url) == site(&self.declared.0);
        if same && page.own && self.declared.0.starts_with("http") {
            return false;
        }
        self.outbox.bridge.recipient().is_none()
    }

    /// The outbox gives out scripts for the document shown. The messages
    /// that document may not have end here.
    #[track_caller]
    fn scripts(&mut self, next: impl FnOnce(&mut Outbox) -> Option<(Option<u64>, String)>) {
        let shown = numbers(&self.outbox.shown);
        let stranger = self.stranger();
        if let Some((call, script)) = next(&mut self.outbox) {
            self.send(call, script);
        }
        let loss = if stranger {
            Loss::Of(shown)
        } else {
            Loss::Never
        };
        self.account(loss);
    }

    #[track_caller]
    fn drive(&mut self) {
        self.scripts(|o| o.next_script().map(|(call, script)| (Some(call), script)));
    }

    fn rest(&mut self) {
        self.scripts(|o| o.rest().map(|script| (None, script)));
    }

    /// The pause after a script that failed is over.
    fn resume(&mut self) {
        self.outbox.resume();
        self.drive();
    }

    /// No script leaves with a message of another declaration.
    fn send(&mut self, call: Option<u64>, script: String) {
        for text in texts(&script) {
            let (_, declaration) = &self.posted[text.parse::<usize>().unwrap()];
            assert_eq!(*declaration, self.declared.1, "{text} left too late");
        }
        self.scripts.push_back((call, script));
    }

    fn post(&mut self) {
        self.history.push(format!("post {}", self.posted.len()));
        let n = self.posted.len();
        self.posted.push((site(&self.declared.0), self.declared.1));
        self.times.push(0);
        // Refused only where no page is shown or to come.
        let shown = self.outbox.has_page() || !self.outbox.failed();
        let no_page = !self.outbox.loading() && !shown;
        let taken = self.outbox.post(format!("<{n}>"));
        assert_eq!(taken, !no_page);
        if taken {
            self.open.insert(n);
        }
        self.drive();
    }

    fn navigate(&mut self, url: String, load: Load) {
        self.history.push(format!("navigate {url} {load:?}"));
        let request = self.outbox.request(&url, load);
        self.outbox.forget_failure();
        if Url::parse(&url).is_err() {
            self.outbox.not_started(request);
            self.outbox.fail(url, load);
            return self.account(Loss::Any);
        }
        self.asked.push_back((url, load));
        self.account(Loss::Never);
    }

    /// The app reloads.
    fn reload(&mut self) {
        self.history.push("reload".into());
        self.rest();
        let failed = self.outbox.take_failed_url();
        let failed = failed.filter(|_| self.outbox.failed());
        let again = failed.or_else(|| self.outbox.pending_request());
        let shown = self.page.as_ref().map(|p| p.url.clone());
        let (url, load) = again.unwrap_or_else(|| {
            let shown = shown.unwrap_or_else(|| self.declared.0.clone());
            (shown, Load::Restore)
        });
        self.navigate(url, load);
        self.drive();
    }

    fn declare(&mut self, url: String) {
        self.history.push(format!("declare {url}"));
        self.rest();
        let valid = Url::parse(&url).is_ok();
        let moved = !valid || site(&url) != site(&self.declared.0);
        self.declared = (url.clone(), self.declared.1 + usize::from(moved));
        let waiting = numbers(&self.outbox.bridge.waiting);
        let ready = self.outbox.declare(&url);
        // The same site keeps all but what waits across a sign-in.
        self.account(if moved { Loss::Any } else { Loss::Of(waiting) });
        if ready {
            self.navigate(url, Load::Declare);
        }
    }

    /// The app's `on_navigation`: anything, then an answer or none yet.
    fn policy(&mut self, id: u64, url: &str, new_window: bool) -> Option<bool> {
        let busy = if self.calm { 0 } else { self.random.below(4) };
        self.asking += 1;
        for _ in 0..busy {
            if self.random.one_in(6) {
                let url = self.any_page();
                self.declare(url);
            } else if self.asking == 1 && self.random.one_in(8) {
                // Another navigation starts before this one is answered.
                self.start();
            } else {
                self.post();
            }
        }
        self.asking -= 1;
        if self.calm || !self.random.one_in(4) {
            let allow = self.random.one_in(2);
            assert!(self.outbox.decide(id, allow).is_none());
        }
        let decision = self.outbox.resolve(id, url, new_window);
        self.history
            .push(format!("policy {id} {url}: {decision:?}"));
        match decision {
            None => self.unanswered.push(id),
            Some(true) if new_window => self.navigate(url.into(), Load::Page),
            _ => {}
        }
        // A refused redirect ends its load.
        self.account(if decision == Some(false) {
            Loss::Any
        } else {
            Loss::Never
        });
        self.drive();
        decision
    }

    fn answer_late(&mut self) {
        if self.unanswered.is_empty() {
            return;
        }
        let id = self.unanswered.remove(0);
        let allow = self.random.one_in(2);
        if let Some(url) = self.outbox.decide(id, allow) {
            self.navigate(url, Load::Page);
        }
        self.drive();
    }

    fn complete(&mut self, id: u64, success: bool) {
        self.history.push(format!("complete {id} {success}"));
        let current = self.outbox.current == Some(id);
        self.outbox.completed(id, success);
        self.account(if current && success {
            Loss::Never
        } else {
            Loss::Any
        });
        self.drive();
    }

    /// A navigation starts: the host's oldest, or one of the page's.
    fn start(&mut self) {
        let own = !self.asked.is_empty() && (self.calm || !self.random.one_in(4));
        let (url, load) = if own {
            self.asked.pop_front().unwrap()
        } else {
            (self.elsewhere(), Load::Page)
        };
        // A fragment of the page shown, which need not end a load.
        let same_document = url.contains('#')
            && load != Load::Restore
            && self
                .page
                .as_ref()
                .is_some_and(|p| p.url.split('#').next() == url.split('#').next());
        self.history
            .push(format!("start {} {url}", self.next_navigation));
        if same_document {
            self.page.as_mut().unwrap().url = url.clone();
            let older = self.outbox.requests.len() > 1;
            self.outbox.moved(&url);
            self.account(if older { Loss::Any } else { Loss::Never });
            self.drive();
            self.outbox.went_to(&url);
            return;
        }
        let id = self.next_navigation;
        self.next_navigation += 1;
        let older = self.outbox.requests.len() > 1;
        let known = self.outbox.starting(id, &url, false);
        self.account(if older { Loss::Any } else { Loss::Never });
        let allowed = known || self.policy(id, &url, false) == Some(true);
        if !allowed {
            self.complete(id, false);
            return;
        }
        let old = self.under_way.replace(Navigation {
            id,
            url,
            committed: false,
        });
        if let Some(old) = old {
            self.complete(old.id, false);
        }
    }

    /// The navigation under way goes on in some way.
    fn proceed(&mut self) {
        let Some(mut navigation) = self.under_way.take() else {
            // The app's loads come first; the page seldom starts one.
            if !self.asked.is_empty() || self.random.one_in(20) {
                self.start();
            }
            return;
        };
        let id = navigation.id;
        if navigation.committed {
            let success = self.calm || !self.random.one_in(5);
            return self.complete(id, success);
        }
        let how = if self.calm { 7 } else { self.random.below(8) };
        match how {
            0 => return self.complete(id, false),
            1 => {
                self.document(None);
                self.outbox.commit(id, true, String::new());
                return self.complete(id, false);
            }
            2 => {
                navigation.url = self.elsewhere();
                assert!(!self.outbox.starting(id, &navigation.url, true));
                if self.policy(id, &navigation.url.clone(), false) != Some(true)
                    || self.under_way.is_some()
                {
                    // Refused, or one that started meanwhile takes over.
                    return self.complete(id, false);
                }
            }
            _ => {
                // Scripts under way meet the new document or the old one.
                self.document(Some(&navigation.url));
                let source = if navigation.url.starts_with("data:") {
                    String::new()
                } else {
                    navigation.url.clone()
                };
                let shown =
                    self.outbox
                        .shown
                        .iter()
                        .chain(self.outbox.evaluating.iter().filter_map(|e| match &e.sent {
                            Sent::Message(post) => Some(post),
                            Sent::Binding(_) => None,
                        }));
                let shown = shown.flat_map(|p| texts(&p.text));
                let shown = shown.map(|t| t.parse().unwrap()).collect();
                self.history.push(format!("commit {id} {}", navigation.url));
                let committed = self.outbox.commit(id, false, source);
                // The page they were for is gone.
                self.account(Loss::Of(shown));
                if let Some(url) = committed {
                    self.drive();
                    self.outbox.went_to(&url);
                }
                navigation.committed = true;
            }
        }
        self.under_way = Some(navigation);
    }

    fn document(&mut self, url: Option<&str>) {
        self.page = url.map(|url| Page {
            url: url.into(),
            key: None,
            own: site(url) == site(&self.declared.0),
            last: 0,
        });
    }

    /// A script runs in the document that is there now: the oldest, or
    /// one that overtakes it.
    fn run_script(&mut self) {
        let overtakes = !self.calm && self.scripts.len() > 1 && self.random.one_in(4);
        let at = usize::from(overtakes);
        let Some((call, script)) = self.scripts.remove(at) else {
            return;
        };
        for (_, script) in self.scripts.range(..at) {
            let late = texts(script);
            self.overtaken
                .extend(late.iter().map(|t| t.parse::<usize>().unwrap()));
        }
        let carried = texts(&script);
        let carried: Vec<usize> = carried.iter().map(|t| t.parse().unwrap()).collect();
        // One that did not run, or whose answer was an error although it did.
        let fault = if self.calm { 9 } else { self.random.below(20) };
        self.history
            .push(format!("script {carried:?}, number {at}, fault {fault}"));
        if fault != 0 {
            self.evaluate(&script);
        }
        if let Some(call) = call {
            let answer = self.outbox.answered(call, fault > 1);
            // Only one that failed goes again, and only once.
            let again = answer == Answer::Later;
            self.account(if again {
                Loss::Never
            } else {
                Loss::Of(carried)
            });
            return self.drive();
        }
        self.account(Loss::Of(carried));
    }

    fn evaluate(&mut self, script: &str) {
        let Some(page) = &mut self.page else {
            return;
        };
        for part in script.lines() {
            if let Some(bind) = part.strip_prefix("this.__aluminiumBind?.('") {
                let (key, expected) = bind.split_once("', ").unwrap();
                let expected = expected.trim_end_matches(')').trim_matches(['"', '\'']);
                page.key = Some(if !key.is_empty() && address(&page.url) == expected {
                    key.into()
                } else {
                    "!".into()
                });
                continue;
            }
            let key = part.split('\'').nth(1).unwrap();
            if page.key.as_deref() != Some(key) {
                continue;
            }
            for text in texts(part) {
                let n: usize = text.parse().unwrap();
                let (posted, shown) = (&self.posted[n].0, site(&page.url));
                assert!(may_move(posted, &shown), "message {n}: {posted}, {shown}");
                self.times[n] += 1;
                assert!(self.times[n] <= TRIES, "message {n} again");
                self.open.remove(&n);
                if !self.overtaken.contains(&n) {
                    assert!(
                        n as u64 >= page.last,
                        "message {n} after {}: {:#?}",
                        page.last,
                        &self.history[self.history.len().saturating_sub(70)..]
                    );
                    page.last = n as u64;
                }
                self.delivered += 1;
            }
        }
    }

    /// The page's process ends, the news maybe after the error page.
    fn crash(&mut self) {
        self.history.push("crash".into());
        // What had left for the page before a new `Url` ends with it.
        let scripts: Vec<usize> = self
            .scripts
            .iter()
            .flat_map(|(_, script)| texts(script))
            .map(|t| t.parse().unwrap())
            .collect();
        self.end_scripts();
        self.document(None);
        let sent = self.outbox.evaluating.iter().filter_map(|e| match &e.sent {
            Sent::Message(post) => Some(texts(&post.text)),
            Sent::Binding(_) => None,
        });
        let sent = sent.flatten().map(|t| t.parse().unwrap());
        let sent = sent.chain(scripts).collect();
        if self.random.one_in(2) {
            self.outbox.commit(1 << 40, true, String::new());
        }
        self.outbox.process_ended();
        let pending = self.outbox.pending_request();
        // What the page had not taken waits for it, unless another comes.
        // One script that ended two processes is not tried again.
        self.account(if pending.is_some() {
            Loss::Any
        } else {
            Loss::Of(sent)
        });
        let url = self.declared.0.clone();
        if self.random.one_in(3) {
            // No restarts left.
            let (url, load) = pending.unwrap_or((url, Load::Restore));
            self.outbox.fail(url, load);
        } else {
            let (url, load) = pending.unwrap_or((url, Load::Restore));
            self.navigate(url, load);
        }
    }

    /// The whole engine ends.
    fn exit(&mut self) {
        self.history.push("exit".into());
        self.end_scripts();
        self.document(None);
        self.asked.clear();
        self.under_way = None;
        self.unanswered.clear();
        self.outbox.restart();
        self.account(Loss::Any);
    }

    /// The process of the page ends: some scripts still ran, and some
    /// answers are still to come.
    fn end_scripts(&mut self) {
        for (call, script) in std::mem::take(&mut self.scripts) {
            if self.random.one_in(2) {
                self.evaluate(&script);
            }
            if self.random.one_in(2) {
                self.late.extend(call);
            }
        }
    }

    /// Whatever went before, everything ends, and then a new `Url` loads
    /// and its message arrives: nothing holds the queue up for good.
    fn settle(&mut self) {
        self.calm = true;
        if !self.outbox.started() {
            if let Some((url, load)) = self.outbox.start() {
                self.navigate(url, load);
            }
        }
        self.end_all();
        self.declare(PAGES[4].into());
        self.post();
        self.end_all();
        assert_eq!(self.times.last(), Some(&1), "the last message is lost");
        assert_eq!(self.outbox.held(), 0);
    }

    fn end_all(&mut self) {
        loop {
            if !self.unanswered.is_empty() {
                self.answer_late();
            } else if self.outbox.paused {
                self.resume();
            } else if !self.scripts.is_empty() {
                self.run_script();
            } else if self.under_way.is_some() {
                self.proceed();
            } else if !self.asked.is_empty() {
                self.start();
            } else {
                return;
            }
        }
    }

    fn step(&mut self) {
        if !self.outbox.started() {
            // The pause: the app goes on.
            match self.random.below(4) {
                0 => {
                    let url = self.any_page();
                    self.declare(url);
                }
                1 => self.post(),
                _ => {
                    if let Some((url, load)) = self.outbox.start() {
                        self.navigate(url, load);
                    }
                }
            }
            return;
        }
        match self.random.below(64) {
            0..=5 => self.post(),
            6..=19 => self.run_script(),
            20..=29 | 40..=59 => self.proceed(),
            30 => self.start(),
            31 => {
                let url = self.any_page();
                self.declare(url);
            }
            32..=34 => self.answer_late(),
            35 => {
                let url = self.elsewhere();
                let id = (1 << 63) + self.next_navigation;
                self.next_navigation += 1;
                self.outbox.consider(id);
                self.policy(id, &url, true);
            }
            36 if self.random.one_in(2) => self.crash(),
            37 if self.random.one_in(2) => self.exit(),
            60 | 61 => self.resume(),
            62 => {
                if let Some(call) = self.late.pop() {
                    let ran = self.random.one_in(2);
                    assert_eq!(self.outbox.answered(call, ran), Answer::Stale);
                    self.account(Loss::Never);
                }
            }
            63 if self.random.one_in(2) => self.reload(),
            // The page's start script asks for its binding again.
            38 => {
                if let Some(page) = &self.page {
                    let url = page.url.clone();
                    assert!(self.outbox.incoming(&url, "").is_none());
                    self.drive();
                }
            }
            _ => {}
        }
    }
}

/// Whatever the order of posts, new Urls, navigations, refusals, crashes
/// and answers, no page gets a message posted while the app declared
/// another site, none gets one twice after an error or a crash more than
/// once, and each page gets them in the order of the posts, unless the
/// engine ran its scripts in another. No message is lost but to a new `Url`,
/// a load that came to nothing, a page that went or may not have it, or a
/// second failure.
#[test]
fn no_order_of_events_gives_a_message_to_another_site() {
    let (mut delivered, mut posted) = (0, 0);
    for seed in 1..=2000 {
        let mut model = Model::new(seed);
        for _ in 0..300 {
            model.step();
        }
        model.settle();
        delivered += model.delivered;
        posted += model.posted.len();
    }
    // The model must not pass by delivering nothing. Most pages it shows
    // are not the app's.
    assert!(delivered * 15 > posted, "{delivered} of {posted}");
}
