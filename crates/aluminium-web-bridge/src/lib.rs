//! The string bridge shared by the native web views. Only an app URL
//! declaration can set the trusted origin. A policy answer permits a
//! navigation, independently of whether its page may exchange messages.
#![forbid(unsafe_code)]

use std::cell::Cell;
use url::{Origin, Url};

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

#[derive(Default)]
pub struct Bridge {
    declared: Option<Url>,
    moved: Option<Origin>,
    opaque_live: bool,
    document: Option<Document>,
    waiting: Vec<String>,
    logged: Cell<bool>,
}

struct Document {
    url: Url,
    key: String,
}

impl Bridge {
    /// Record the app's address before following redirects. The document
    /// on screen keeps its own key until the next commit.
    pub fn declare(&mut self, address: &str) {
        self.declared = parse(address);
        self.moved = None;
        // A fragment change on a local page need not produce a commit.
        self.opaque_live = self.opaque_live
            && self
                .document
                .as_ref()
                .zip(self.declared.as_ref())
                .is_some_and(|(doc, url)| same_document_address(&doc.url, url));
        self.waiting.clear();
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

    /// Document-start scripts can run after commit on a streamed response.
    /// Repeat the same binding before delivering the queue, in script order.
    /// Messages already waiting for the app survive a sign-in detour.
    pub fn finish(&mut self, mut queued: Vec<String>) -> Vec<String> {
        let mut scripts = vec![self.binding()];
        if self.document.is_none() && self.declared.as_ref().and_then(network_origin).is_some() {
            self.waiting.append(&mut queued);
            return scripts;
        }
        let waiting = std::mem::take(&mut self.waiting);
        scripts.extend(
            waiting
                .into_iter()
                .chain(queued)
                .filter_map(|m| self.delivery(&m)),
        );
        scripts
    }

    /// No current document (process exit or engine error page).
    pub fn clear(&mut self) {
        self.document = None;
        self.logged.set(false);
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

    /// The engine's sender check and the document stamp must both match.
    pub fn receive<'a>(&self, sender_matches: bool, text: &'a str) -> Option<&'a str> {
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
    pub fn delivery(&self, message: &str) -> Option<String> {
        let Some(doc) = &self.document else {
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

fn parse(address: &str) -> Option<Url> {
    let mut url = Url::parse(address).ok()?;
    url.set_fragment(None);
    Some(url)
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

    fn posted(bridge: &Bridge) -> String {
        format!("{}hello", bridge.document.as_ref().unwrap().key)
    }

    #[test]
    fn only_the_declared_tuple_exchanges_messages() {
        let mut b = Bridge::default();
        b.declare("https://EXAMPLE.org:443/a");
        b.commit("https://EXAMPLE.org:443/a", Load::Declare);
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
            let held = b.finish(vec!["waiting".into()]);
            assert!(!held.iter().any(|script| script.contains("waiting")));
            b.commit(start, Load::Page);
            let ready = b.finish(vec!["later".into()]);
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
