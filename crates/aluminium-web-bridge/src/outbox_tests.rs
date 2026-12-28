use super::*;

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
    // It did not run: it comes first again, once.
    assert_eq!(o.answered(call, false), Answer::Later);
    let (call, script) = o.next_script().unwrap();
    assert_eq!(texts(&script), ["one"]);
    assert_eq!(o.answered(call, false), Answer::Next, "given up");
    assert_eq!(drain(&mut o), ["two"]);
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

const PAGES: [&str; 10] = [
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
];

/// What a page's messages are kept to: its origin, or its own address.
fn site(url: &str) -> String {
    let url = Url::parse(url).unwrap();
    match url.origin() {
        origin if origin.is_tuple() => origin.ascii_serialization(),
        _ => url.as_str().split('#').next().unwrap().to_owned(),
    }
}

/// A document as the start script makes it: it takes a key only for its
/// own address, and messages only with that key.
struct Page {
    url: String,
    key: Option<String>,
    last: u64,
}

struct Navigation {
    id: u64,
    url: String,
    committed: bool,
}

/// An engine that does everything WebView2 may, in any order.
struct Model {
    random: Random,
    /// Nothing goes wrong any more (see `settle`).
    calm: bool,
    outbox: Outbox,
    page: Option<Page>,
    /// Loads the host asked for that have not started.
    asked: VecDeque<String>,
    under_way: Option<Navigation>,
    next_navigation: u64,
    /// Navigations cancelled until the app answers.
    unanswered: Vec<u64>,
    /// Scripts on their way: the number to answer to, if any.
    scripts: VecDeque<(Option<u64>, String)>,
    /// The app's `Url`, and how many times it went to another site.
    declared: (String, usize),
    /// For each message, the site it was posted for and that count.
    posted: Vec<(String, usize)>,
    times: Vec<u8>,
    delivered: usize,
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
            declared: (PAGES[0].into(), 0),
            posted: Vec::new(),
            times: Vec::new(),
            delivered: 0,
        };
        model.outbox.declare(PAGES[0]);
        model
    }

    fn any_page(&mut self) -> String {
        PAGES[self.random.below(PAGES.len() as u64) as usize].into()
    }

    fn drive(&mut self) {
        if let Some((call, script)) = self.outbox.next_script() {
            self.send(Some(call), script);
        }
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
        let text = format!("<{}>", self.posted.len());
        self.posted.push((site(&self.declared.0), self.declared.1));
        self.times.push(0);
        self.outbox.post(text);
        self.drive();
    }

    fn navigate(&mut self, url: String, load: Load) {
        self.outbox.request(&url, load);
        self.asked.push_back(url);
    }

    fn declare(&mut self, url: String) {
        if let Some(rest) = self.outbox.rest() {
            self.send(None, rest);
        }
        let moved = site(&url) != site(&self.declared.0);
        self.declared = (url.clone(), self.declared.1 + usize::from(moved));
        if self.outbox.declare(&url) {
            self.navigate(url, Load::Declare);
        }
    }

    /// The app's `on_navigation`: anything, then an answer or none yet.
    fn policy(&mut self, id: u64, url: &str, new_window: bool) -> Option<bool> {
        let busy = if self.calm { 0 } else { self.random.below(4) };
        for _ in 0..busy {
            if self.random.one_in(6) {
                let url = self.any_page();
                self.declare(url);
            } else {
                self.post();
            }
        }
        if self.calm || !self.random.one_in(4) {
            let allow = self.random.one_in(2);
            assert!(self.outbox.decide(id, allow).is_none());
        }
        let decision = self.outbox.resolve(id, url, new_window);
        match decision {
            None => self.unanswered.push(id),
            Some(true) if new_window => self.navigate(url.into(), Load::Page),
            _ => {}
        }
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
        self.outbox.completed(id, success);
        self.drive();
    }

    /// A navigation starts: the host's oldest, or one of the page's.
    fn start(&mut self) {
        let own = !self.asked.is_empty() && (self.calm || !self.random.one_in(4));
        let url = if own {
            self.asked.pop_front().unwrap()
        } else {
            self.any_page()
        };
        // A fragment of the page shown, which need not end a load.
        let same_document = url.contains('#')
            && self
                .page
                .as_ref()
                .is_some_and(|p| p.url.split('#').next() == url.split('#').next());
        if same_document {
            self.page.as_mut().unwrap().url = url.clone();
            self.outbox.moved(&url);
            self.drive();
            self.outbox.went_to(&url);
            return;
        }
        let id = self.next_navigation;
        self.next_navigation += 1;
        let allowed =
            self.outbox.starting(id, &url, false) || self.policy(id, &url, false) == Some(true);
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
                navigation.url = self.any_page();
                assert!(!self.outbox.starting(id, &navigation.url, true));
                if self.policy(id, &navigation.url.clone(), false) != Some(true) {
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
                if let Some(url) = self.outbox.commit(id, false, source) {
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
            last: 0,
        });
    }

    /// The oldest script runs in the document that is there now.
    fn run_script(&mut self) {
        let Some((call, script)) = self.scripts.pop_front() else {
            return;
        };
        // One that did not run, or whose answer was an error although it did.
        let fault = if self.calm { 9 } else { self.random.below(20) };
        if fault != 0 {
            self.evaluate(&script);
        }
        if let Some(call) = call {
            self.outbox.answered(call, fault > 1);
            self.drive();
        }
    }

    fn evaluate(&mut self, script: &str) {
        let Some(page) = &mut self.page else {
            return;
        };
        for part in script.lines() {
            if let Some(bind) = part.strip_prefix("this.__aluminiumBind?.('") {
                let (key, address) = bind.split_once("', ").unwrap();
                let expected = address.trim_end_matches(')').trim_matches(['"', '\'']);
                page.key = Some(if !key.is_empty() && site(&page.url) == expected {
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
                // A redirect of the app's own load may add or drop `www.`.
                let bare = |site: &str| site.replace("://www.", "://");
                let (posted, shown) = (&self.posted[n].0, site(&page.url));
                assert_eq!(bare(posted), bare(&shown), "message {n}");
                self.times[n] += 1;
                assert!(self.times[n] <= TRIES, "message {n} again");
                assert!(n as u64 >= page.last, "message {n} after {}", page.last);
                page.last = n as u64;
                self.delivered += 1;
            }
        }
    }

    /// The page's process ends, the news maybe after the error page.
    fn crash(&mut self) {
        self.scripts.clear();
        self.document(None);
        if self.random.one_in(2) {
            self.outbox.commit(1 << 40, true, String::new());
        }
        self.outbox.process_ended();
        let pending = self.outbox.pending_request();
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
        self.scripts.clear();
        self.document(None);
        self.asked.clear();
        self.under_way = None;
        self.unanswered.clear();
        self.outbox.restart();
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
        match self.random.below(60) {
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
                let url = self.any_page();
                let id = (1 << 63) + self.next_navigation;
                self.next_navigation += 1;
                self.outbox.consider(id);
                self.policy(id, &url, true);
            }
            36 if self.random.one_in(2) => self.crash(),
            37 if self.random.one_in(2) => self.exit(),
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
/// once, and each page gets them in the order of the posts.
#[test]
fn no_order_of_events_gives_a_message_to_another_site() {
    let (mut delivered, mut posted) = (0, 0);
    for seed in 1..=3000 {
        let mut model = Model::new(seed);
        for _ in 0..300 {
            model.step();
        }
        model.settle();
        delivered += model.delivered;
        posted += model.posted.len();
    }
    // The model must not pass by delivering nothing.
    assert!(delivered * 10 > posted, "{delivered} of {posted}");
}
