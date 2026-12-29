//! The string bridge shared by the native web views. Only an app URL
//! declaration can set the trusted origin. A policy answer permits a
//! navigation, independently of whether its page may exchange messages.
#![forbid(unsafe_code)]

use std::cell::Cell;
use url::{Origin, Url};

mod outbox;
pub use outbox::{canonical, Answer, Completed, Outbox};

/// The main-frame document start script. The engine supplies the transport.
pub fn script(send: &str, received: &str) -> String {
    include_str!("bridge.js")
        .replace("SEND_TO_HOST", send)
        .replace("/*RECEIVED*/", received)
}

pub fn webkit_script() -> String {
    script(
        "window.webkit.messageHandlers.aluminium.postMessage.bind(window.webkit.messageHandlers.aluminium)",
        "window.webkit.messageHandlers.aluminiumReceived?.postMessage(message);",
    )
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// A new Url prop, including its redirect chain.
    Declare,
    /// Reload or process recovery.
    Restore,
    /// Including new windows loaded in place.
    #[default]
    Page,
}

/// The document-start script announces itself before posting page messages.
pub enum Incoming<'a> {
    Bind(String),
    Message(&'a str),
}

/// A message of the app's, stamped with the declaration it was posted
/// under. [`Bridge::deliver`] gives it to no page of another one. A backend
/// keeps these, not text, for whatever a message has to wait.
#[derive(Clone, Debug)]
pub struct Post {
    text: String,
    declaration: u64,
    /// Its place among the view's posts.
    order: u64,
    /// How often a script with it was sent.
    tries: u8,
}

const MAX_MESSAGES: usize = 1024;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct Bridge {
    declared: Option<Url>,
    /// Counts the declarations that replaced another site or document.
    declaration: u64,
    /// The app has declared something (which need not be a valid URL).
    any_declared: bool,
    posts: u64,
    moved: Option<Origin>,
    opaque_live: bool,
    document: Option<Document>,
    waiting: Vec<Post>,
    logged: Cell<bool>,
    overflow_logged: Cell<bool>,
}

struct Document {
    url: Url,
    key: String,
}

impl Bridge {
    /// Record the app's address before following redirects. The document
    /// on screen keeps its own key until the next commit.
    pub fn declare(&mut self, address: &str) {
        let declared = parse(address);
        // What was posted before the first declaration is for it.
        let same = !self.any_declared
            || self
                .declared
                .as_ref()
                .zip(declared.as_ref())
                .is_some_and(|(old, new)| same_scope(old, new));
        if !same {
            self.declaration += 1;
        }
        self.any_declared = true;
        self.declared = declared;
        self.moved = None;
        // A fragment change on a local page need not produce a commit. The
        // document kept its grant if the app asked for another page in the
        // meantime and that one never came.
        self.opaque_live = self
            .document
            .as_ref()
            .zip(self.declared.as_ref())
            .is_some_and(|(doc, url)| same_document_address(&doc.url, url));
        self.waiting.clear();
        self.overflow_logged.set(false);
    }

    /// Only a redirect of the app's load can add a second network origin.
    /// Other schemes have document scope, including local files.
    fn accepts(&mut self, url: &Url, load: Load) -> bool {
        let Some(declared) = &self.declared else {
            return false;
        };
        if let Some(site) = network_origin(declared) {
            let Some(origin) = network_origin(url) else {
                return false;
            };
            if site == origin {
                return true;
            }
            if load == Load::Declare && site_move(declared, url) {
                self.moved = Some(origin.clone());
            }
            return self.moved.as_ref() == Some(&origin);
        }
        self.opaque_live = match load {
            Load::Declare => declared == url,
            Load::Restore => self.opaque_live && same_document_address(declared, url),
            Load::Page => false,
        };
        self.opaque_live
    }

    pub fn commit(&mut self, address: &str, load: Load) -> String {
        self.clear();
        let Some(url) = parse(address) else {
            self.opaque_live = false;
            return self.binding();
        };
        if self.accepts(&url, load) {
            // Each committed main frame gets a fresh document key.
            let mut bytes = [0; 16];
            if getrandom::fill(&mut bytes).is_ok() {
                let key = format!("{:032x}", u128::from_ne_bytes(bytes));
                self.document = Some(Document { url, key });
            }
        }
        self.binding()
    }

    fn binding(&self) -> String {
        let Some(doc) = &self.document else {
            return "this.__aluminiumBind?.('', '')".into();
        };
        let expected = network_origin(&doc.url)
            .map_or_else(|| doc.url.to_string(), |o| o.ascii_serialization());
        format!(
            "this.__aluminiumBind?.('{}', {})",
            doc.key,
            js_string(&expected)
        )
    }

    /// An old document may send until commit. Only a document matching
    /// the current declaration may receive, even when a load stops.
    fn recipient(&self) -> Option<&Document> {
        let doc = self.document.as_ref()?;
        let declared = self.declared.as_ref()?;
        let matches = match network_origin(declared) {
            Some(site) => network_origin(&doc.url)
                .is_some_and(|origin| origin == site || self.moved.as_ref() == Some(&origin)),
            None => self.opaque_live && same_document_address(declared, &doc.url),
        };
        matches.then_some(doc)
    }

    /// One budget covers the native load queue and messages held across
    /// sign-in. Keep the earlier messages in order when the queue fills.
    pub fn has_room<'a>(
        &self,
        pending: impl ExactSizeIterator<Item = &'a Post>,
        message: &str,
    ) -> bool {
        let fits = self.waiting.len() + pending.len() < MAX_MESSAGES
            && message.len() <= MAX_BYTES
            && self
                .waiting
                .iter()
                .map(|p| p.text.len())
                .chain(pending.map(|p| p.text.len()))
                .sum::<usize>()
                <= MAX_BYTES - message.len();
        if !fits && !self.overflow_logged.replace(true) {
            eprintln!("aluminium: web message dropped (waiting queue full)");
        }
        fits
    }

    /// Stamp `text` as posted under the declaration in force.
    pub fn post(&mut self, text: String) -> Post {
        self.posts += 1;
        Post {
            text,
            declaration: self.declaration,
            order: self.posts,
            tries: 0,
        }
    }

    /// Whether the declaration `post` was made under still stands. A new
    /// `Url` on the same HTTP(S) origin (or the same document otherwise)
    /// does not replace it.
    pub fn current(&self, post: &Post) -> bool {
        post.declaration == self.declaration
    }

    /// Drop what waits in `queued` for a declaration that was replaced:
    /// [`deliver`](Self::deliver) refuses it anyway, and it must not take
    /// up room. For just after [`declare`](Self::declare); how many went.
    pub fn drop_replaced(&self, queued: &mut Vec<Post>) -> usize {
        let before = queued.len();
        queued.retain(|post| self.current(post));
        let count = before - queued.len();
        dropped(count, "the app declared another page");
        count
    }

    /// The script that delivers `post`, however it came to be sent now:
    /// `None` if its declaration was replaced or the document shown may
    /// not receive.
    pub fn deliver(&self, post: &Post) -> Option<String> {
        if !self.current(post) {
            self.log_drop();
            return None;
        }
        self.delivery(&post.text)
    }

    /// Document-start scripts can run after commit on a streamed response.
    /// Repeat the same binding before delivering the queue, in script order.
    /// Messages already waiting for the app survive a sign-in detour.
    pub fn finish(&mut self, queued: Vec<Post>) -> Vec<String> {
        let (binding, posts) = self.finish_posts(queued);
        binding
            .into_iter()
            .chain(posts.iter().filter_map(|p| self.deliver(p)))
            .collect()
    }

    /// `finish` for a host that evaluates one script at a time: the
    /// binding, and the posts to `deliver` one by one, so each is checked
    /// against the document shown at that moment.
    pub(crate) fn finish_posts(&mut self, queued: Vec<Post>) -> (Option<String>, Vec<Post>) {
        let trusted = self.recipient().is_some();
        // Finish binding a new document (including a denied one), but
        // leave an earlier document's existing send key alone.
        let binding = (trusted || self.document.is_none()).then(|| self.binding());
        if !trusted && self.declared.as_ref().and_then(network_origin).is_some() {
            for post in queued {
                if self.has_room(std::iter::empty(), &post.text) {
                    self.waiting.push(post);
                }
            }
            return (binding, Vec::new());
        }
        self.overflow_logged.set(false);
        let mut posts = std::mem::take(&mut self.waiting);
        posts.extend(queued);
        (binding, posts)
    }

    /// No current document (process exit or engine error page).
    pub fn clear(&mut self) {
        self.document = None;
        self.logged.set(false);
    }

    /// Whether the current document is entitled to receive app messages.
    pub fn trusted_document(&self) -> bool {
        self.recipient().is_some()
    }

    /// Match an engine URL (WebView2 message source or WebKitGTK view URI).
    pub fn matches_url(&self, address: &str) -> bool {
        self.document.as_ref().is_some_and(|doc| {
            parse(address).is_some_and(|url| match &network_origin(&doc.url) {
                Some(origin) => network_origin(&url).as_ref() == Some(origin),
                None => same_document_address(&doc.url, &url),
            })
        })
    }

    /// WKSecurityOrigin reports zero for an omitted port. A document-only
    /// grant also requires the key, including when WebKit gives no tuple.
    pub fn matches_frame(&self, scheme: &str, host: &str, port: isize) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        match &network_origin(&doc.url) {
            Some(Origin::Tuple(protocol, domain, number)) => {
                protocol.eq_ignore_ascii_case(scheme)
                    && domain.to_string().eq_ignore_ascii_case(host)
                    && ((*number as isize) == port || (port == 0 && doc.url.port().is_none()))
            }
            _ => scheme.is_empty() || scheme.eq_ignore_ascii_case(doc.url.scheme()),
        }
    }

    /// The empty transport string asks for a repeat of the current
    /// binding only. An empty application message still carries its key.
    pub fn incoming<'a>(&self, sender_matches: bool, text: &'a str) -> Option<Incoming<'a>> {
        if text.is_empty() {
            return (sender_matches && self.recipient().is_some())
                .then(|| Incoming::Bind(self.binding()));
        }
        self.receive(sender_matches, text).map(Incoming::Message)
    }

    /// The engine's sender check and the document stamp must both match.
    fn receive<'a>(&self, sender_matches: bool, text: &'a str) -> Option<&'a str> {
        let message = self
            .document
            .as_ref()
            .filter(|_| sender_matches)
            .and_then(|doc| text.strip_prefix(&doc.key));
        if message.is_none() {
            self.log_drop();
        }
        message
    }

    fn log_drop(&self) {
        if !self.logged.replace(true) {
            eprintln!("aluminium: web message dropped (outside trusted origin or document)");
        }
    }

    /// Check again inside the destination document. Script evaluation is
    /// asynchronous and a different document may be current by then.
    fn delivery(&self, message: &str) -> Option<String> {
        let Some(doc) = self.recipient() else {
            self.log_drop();
            return None;
        };
        Some(format!(
            "if (this.__aluminiumDocument === '{}') {{ this.__aluminiumReceive({}); }}",
            doc.key,
            js_string(message)
        ))
    }
}

fn dropped(count: usize, why: &str) {
    if count > 0 {
        eprintln!("aluminium: {count} web message(s) dropped ({why})");
    }
}

/// Whether `address` is a `javascript:` one: a script for the page on screen,
/// not a page. Read as a browser reads it, with leading spaces, line breaks
/// inside and in any case.
pub fn is_script(address: &str) -> bool {
    parse(address).is_some_and(|url| url.scheme() == "javascript")
}

fn parse(address: &str) -> Option<Url> {
    let mut url = Url::parse(address).ok()?;
    url.set_fragment(None);
    Some(url)
}

/// Whether a message for the app's page at `a` is also one for `b`.
fn same_scope(a: &Url, b: &Url) -> bool {
    match (network_origin(a), network_origin(b)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => same_document_address(a, b),
        _ => false,
    }
}

fn same_document_address(a: &Url, b: &Url) -> bool {
    // A local document can update its query using the history API.
    // The key still identifies this particular load of the file.
    if a.scheme() == "file" && b.scheme() == "file" {
        return a[..url::Position::AfterPath] == b[..url::Position::AfterPath];
    }
    a == b
}

/// Both addresses are HTTP(S). The URL parser elides explicit default ports.
fn site_move(from: &Url, to: &Url) -> bool {
    let (Some(a), Some(b)) = (from.host_str(), to.host_str()) else {
        return false;
    };
    from.port().is_none()
        && to.port().is_none()
        && (from.scheme() == to.scheme() || (from.scheme() == "http" && to.scheme() == "https"))
        && a.strip_prefix("www.").unwrap_or(a) == b.strip_prefix("www.").unwrap_or(b)
}

fn network_origin(url: &Url) -> Option<Origin> {
    matches!(url.scheme(), "http" | "https").then(|| url.origin())
}

/// `text` as a JavaScript string literal.
pub fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Line terminators in JavaScript, though not in JSON.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `texts` as posted now.
    fn posts(b: &mut Bridge, texts: &[&str]) -> Vec<Post> {
        texts.iter().map(|t| b.post((*t).into())).collect()
    }

    fn finish(b: &mut Bridge, texts: &[&str]) -> Vec<String> {
        let queued = posts(b, texts);
        b.finish(queued)
    }

    fn posted(bridge: &Bridge) -> String {
        format!("{}hello", bridge.document.as_ref().unwrap().key)
    }

    #[test]
    fn a_post_ends_with_the_declaration_it_was_made_under() {
        for (first, next, stands) in [
            ("https://a.test/", "https://a.test/other#x", true),
            ("https://a.test/", "https://a.test:443/", true),
            ("https://a.test/", "http://a.test/", false),
            ("https://a.test/", "https://www.a.test/", false),
            ("https://a.test/", "https://a.test:8443/", false),
            ("https://a.test/", "not a URL", false),
            ("not a URL", "not a URL", false),
            ("file:///a", "file:///a#x", true),
            ("file:///a", "file:///b", false),
            ("data:text/html,a", "data:text/html,b", false),
        ] {
            let mut b = Bridge::default();
            let early = b.post("before any".into());
            b.declare(first);
            assert!(b.current(&early));
            let post = b.post("first".into());
            b.declare(next);
            assert_eq!(b.current(&post), stands, "{first} to {next}");
            // Going back does not bring it back.
            b.declare(first);
            assert_eq!(b.current(&post), stands, "{first} to {next} and back");
            b.commit(first, Load::Declare);
            assert_eq!(b.deliver(&post).is_some(), stands);
        }
    }

    #[test]
    fn only_the_declared_tuple_exchanges_messages() {
        let mut b = Bridge::default();
        b.declare("https://EXAMPLE.org:443/a");
        let script = b.commit("https://EXAMPLE.org:443/a", Load::Declare);
        assert!(matches!(b.incoming(true, ""), Some(Incoming::Bind(repeat)) if repeat == script));
        assert!(b.incoming(false, "").is_none());
        let key = &b.document.as_ref().unwrap().key;
        assert!(matches!(b.incoming(true, key), Some(Incoming::Message(""))));
        assert!(b.matches_frame("https", "example.org", 0));
        assert!(b.matches_frame("https", "example.org", 443));
        assert!(!b.matches_frame("https", "example.org", 80));
        assert!(!b.matches_frame("http", "example.org", 443));
        assert!(!b.matches_frame("", "", 0));
        let text = posted(&b);
        assert_eq!(b.receive(true, &text), Some("hello"));
        for other in [
            "http://example.org:443/",
            "https://example.org:8443/",
            "https://other.example.org/",
            "https://example.org@other.test/",
            "data:text/html,hello",
            "about:blank",
            "not a URL",
        ] {
            assert!(!b.matches_url(other));
            assert_eq!(b.receive(false, &text), None);
            b.commit(other, Load::Page);
            assert!(b.delivery("message").is_none());
            assert_eq!(b.receive(true, &text), None);
            b.commit("https://example.org/b?q=1#x", Load::Page);
            assert!(b.delivery("message").is_some());
            assert!(b.matches_url("https://example.org/c"));
        }
    }

    #[test]
    fn a_new_declaration_changes_the_origin_but_a_restart_does_not() {
        let mut b = Bridge::default();
        b.declare("https://one.test/");
        b.commit("https://one.test/", Load::Declare);
        b.commit("https://two.test/", Load::Page);
        b.clear();
        b.commit("https://two.test/", Load::Restore);
        assert!(b.delivery("message").is_none());
        b.declare("https://two.test/");
        b.commit("https://two.test/", Load::Declare);
        assert!(b.delivery("message").is_some());
        b.commit("https://one.test/", Load::Page);
        assert!(b.delivery("message").is_none());
    }

    #[test]
    fn document_scope_survives_a_fragment_but_not_another_commit() {
        for url in [
            "about:blank",
            "data:text/html,hi",
            "file:///page.html",
            "custom:opaque",
        ] {
            let mut b = Bridge::default();
            b.declare(url);
            b.commit(url, Load::Declare);
            let text = posted(&b);
            assert!(b.matches_url(&format!("{url}#fragment")));
            assert_eq!(b.receive(true, &text), Some("hello"));
            assert!(b.delivery("message").is_some());
            b.commit(url, Load::Page);
            assert!(b.delivery("message").is_none());
            assert!(!b.matches_url(url));
            b.commit(url, Load::Restore);
            assert!(b.delivery("message").is_none());
            b.declare(url);
            b.commit(url, Load::Declare);
            assert_eq!(b.receive(true, &text), None);
            assert_eq!(b.receive(true, &posted(&b)), Some("hello"));
        }
    }

    #[test]
    fn late_messages_do_not_cross_commits_or_views() {
        let mut b = Bridge::default();
        let mut other = Bridge::default();
        let url = "http://[::1]:50000/";
        b.declare(url);
        b.commit(url, Load::Declare);
        assert!(b.matches_frame("http", "[::1]", 50000));
        other.declare(url);
        other.commit(url, Load::Declare);
        let late = posted(&b);
        assert_eq!(other.receive(true, &late), None);
        b.commit(url, Load::Page);
        assert_eq!(b.receive(true, &late), None);
        assert_eq!(b.receive(true, "hello"), None);
        b.clear();
        assert!(b.delivery("message").is_none());
    }

    #[test]
    fn a_site_move_keeps_both_origins_until_the_next_declaration() {
        for (start, landing) in [
            ("https://example.com", "https://www.example.com"),
            ("https://www.example.com", "https://example.com"),
            ("http://example.com:80", "https://example.com:443"),
            ("http://example.com", "https://www.example.com"),
        ] {
            let mut b = Bridge::default();
            b.declare(start);
            b.commit(start, Load::Declare);
            b.commit(landing, Load::Page);
            assert!(b.delivery("before the redirect").is_none());
            b.declare(start);
            b.commit(landing, Load::Declare);
            assert!(b.delivery("hello").is_some());
            b.commit(start, Load::Page);
            assert_eq!(b.receive(true, &posted(&b)), Some("hello"));
            b.commit(landing, Load::Page);
            assert!(b.delivery("again").is_some());
            b.declare("https://other.test");
            b.commit("https://other.test", Load::Declare);
            b.commit(landing, Load::Page);
            assert!(b.delivery("hello").is_none());
        }
    }

    #[test]
    fn a_redirect_elsewhere_leaves_only_the_declared_origin() {
        for (start, landing) in [
            ("https://example.com", "http://example.com"),
            ("https://example.com", "https://login.example.com"),
            ("https://example.com", "https://www.example.com:8443"),
            ("https://example.com:8443", "https://www.example.com"),
            ("https://example.com", "https://www.www.example.com"),
            ("https://www.example.com", "https://www.www.example.com"),
            ("https://example.com", "data:text/html,hi"),
            ("https://example.com", "about:blank"),
            ("https://example.com", "https://login.test"),
        ] {
            let mut b = Bridge::default();
            b.declare(start);
            b.commit(landing, Load::Declare);
            assert!(b.delivery("hello").is_none(), "{start} to {landing}");
            assert_eq!(b.receive(true, "hi"), None);
            assert!(b.incoming(true, "").is_none());
            let held = finish(&mut b, &["waiting"]);
            assert!(!held.iter().any(|script| script.contains("waiting")));
            b.commit(start, Load::Page);
            let ready = finish(&mut b, &["later"]);
            assert!(ready[1].contains("waiting"));
            assert!(ready[2].contains("later"));
            assert_eq!(b.receive(true, &posted(&b)), Some("hello"));
            b.commit(landing, Load::Page);
            assert!(b.delivery("again").is_none());
        }
    }

    #[test]
    fn a_file_keeps_its_key_when_the_query_changes() {
        let mut b = Bridge::default();
        let file = "file:///a.html?v=1";
        b.declare(file);
        b.commit(file, Load::Declare);
        let text = posted(&b);
        assert_eq!(
            b.receive(b.matches_url("file:///a.html?v=2#title"), &text),
            Some("hello")
        );
        assert!(!b.matches_url("file:///b.html?v=2"));
        b.declare("file:///a.html?v=2#title");
        b.commit("file:///a.html?v=2#title", Load::Restore);
        assert!(b.delivery("after a fragment and app reload").is_some());
        b.commit("file:///a.html?v=2", Load::Page);
        assert_eq!(b.receive(true, &text), None);
    }

    #[test]
    fn a_local_document_receives_again_when_the_app_returns_before_commit() {
        let mut b = Bridge::default();
        let a = "file:///a.html";
        b.declare(a);
        b.commit(a, Load::Declare);
        let before = b.delivery("hello").unwrap();

        b.declare("file:///b.html");
        assert!(b.delivery("for b").is_none());
        b.declare(a);
        assert_eq!(b.delivery("hello"), Some(before));
    }

    #[test]
    fn returning_to_a_local_address_does_not_bind_a_page_initiated_reload() {
        let mut b = Bridge::default();
        let a = "file:///a.html";
        b.declare(a);
        b.commit(a, Load::Declare);
        b.commit(a, Load::Page);

        b.declare("file:///b.html");
        b.declare(a);
        assert!(b.delivery("hello").is_none());
        b.commit(a, Load::Restore);
        assert!(b.delivery("after reload").is_none());
    }

    #[test]
    fn a_new_declaration_changes_the_recipient_before_commit() {
        for (first, next) in [
            ("http://localhost:8000/", "http://localhost:8001/"),
            ("https://example.com/", "https://www.example.com/"),
            ("file:///first", "file:///second"),
            ("about:blank", "about:blank?next"),
            ("https://example.org/", "not a URL"),
        ] {
            let mut b = Bridge::default();
            b.declare(first);
            b.commit(first, Load::Declare);
            let text = posted(&b);
            b.declare(next);
            assert_eq!(b.receive(true, &text), Some("hello"));
            assert!(b.delivery("after").is_none(), "{first} to {next}");
        }
    }

    #[test]
    fn finishing_an_old_page_cannot_flush_the_new_sites_queue() {
        let mut b = Bridge::default();
        let first = "https://example.com/";
        let second = "https://www.example.com/";
        b.declare(first);
        b.commit(second, Load::Declare);
        assert!(b.delivery("before").is_some());
        b.declare(first);
        let scripts = finish(&mut b, &["waiting"]);
        assert!(scripts.is_empty());
        assert!(b.incoming(true, "").is_none());
        b.commit(first, Load::Declare);
        assert!(b.finish(vec![]).iter().any(|s| s.contains("waiting")));
    }

    #[test]
    fn waiting_messages_have_a_byte_limit() {
        let mut b = Bridge::default();
        b.declare("https://app.test/");
        b.commit("https://sign-in.test/", Load::Declare);
        let limit = 16 * 1024 * 1024;
        let document = "é".repeat(limit / 2);
        assert!(b.has_room(std::iter::empty(), &document));
        finish(&mut b, &[&document, "over"]);
        finish(&mut b, &["also over"]);
        assert_eq!(b.waiting.len(), 1);
        assert_eq!(b.waiting[0].text.len(), limit);
        assert!(b.overflow_logged.get());
        assert!(!b.has_room(std::iter::empty(), "later"));
        b.declare("https://next.test/");
        assert!(!b.overflow_logged.get());
        let pending = posts(&mut b, &[&"a".repeat(limit - 1)]);
        assert!(!b.has_room(pending.iter(), "é"));
        assert!(b.has_room(pending.iter(), "b"));
    }

    /// A backend that keeps its queue over a new declaration, in a load
    /// that never came or in a restart, still gives none of it to the next
    /// page.
    #[test]
    fn what_waited_for_a_replaced_page_is_not_finished_into_the_next() {
        for (next, stands) in [("https://b.test/", false), ("https://a.test/2", true)] {
            let mut b = Bridge::default();
            b.declare("https://a.test/");
            let mut queued = posts(&mut b, &["for a"]);
            b.clear();
            b.declare(next);
            let mut kept = queued.clone();
            assert_eq!(b.drop_replaced(&mut kept), usize::from(!stands));
            assert_eq!(kept.len(), usize::from(stands));
            queued.extend(posts(&mut b, &["for next"]));
            b.commit(next, Load::Declare);
            let scripts = b.finish(queued);
            assert_eq!(scripts.iter().any(|s| s.contains("for a")), stands);
            assert!(scripts.last().unwrap().contains("for next"));
        }
    }

    #[test]
    fn messages_become_javascript_string_literals() {
        assert_eq!(js_string("plain"), r#""plain""#);
        assert_eq!(js_string("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(js_string("1\n2\u{2028}3"), r#""1\n2\u20283""#);
        assert_eq!(js_string("\u{1}"), r#""\u0001""#);
        assert_eq!(js_string("héllo 🌍"), "\"héllo 🌍\"");
    }

    #[test]
    fn empty_messages_also_have_a_limit() {
        let mut b = Bridge::default();
        b.declare("https://app.test/");
        b.commit("https://sign-in.test/", Load::Declare);
        finish(&mut b, &[""; 1025]);
        assert_eq!(b.waiting.len(), 1024);
        assert!(!b.has_room(std::iter::empty(), ""));
        b.commit("https://app.test/", Load::Page);
        assert_eq!(b.finish(Vec::new()).len(), 1025); // One bind, then 1,024 messages.
        assert!(!b.overflow_logged.get());
    }

    #[test]
    fn drops_are_reported_once_per_document() {
        let mut b = Bridge::default();
        for url in ["https://one.example", "https://two.example"] {
            b.commit(url, Load::Page);
            assert!(!b.logged.get());
            for _ in 0..3 {
                assert!(b.receive(false, "hi").is_none());
                assert!(b.delivery("hello").is_none());
                assert!(b.logged.get());
            }
        }
    }
}
