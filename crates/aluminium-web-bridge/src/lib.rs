//! The string bridge shared by the native web views. Only an app URL
//! declaration can set the trusted origin. A policy answer permits a
//! navigation, independently of whether its page may exchange messages.
#![forbid(unsafe_code)]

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
    trusted: Option<Url>,
    document: Option<Document>,
}

struct Document {
    url: Url,
    key: String,
}

impl Bridge {
    /// Commit the final address, after redirects. Non-network URLs (including
    /// local files) have document scope. Never compare two opaque origins
    /// by their serialization, even for two loads of the same URL.
    pub fn commit(&mut self, address: &str, load: Load) -> String {
        self.document = None;
        // An opaque grant ends when the page goes elsewhere, even if a
        // later load or automatic restart happens to use the same address.
        if load == Load::Declare
            || (load == Load::Page
                && self
                    .trusted
                    .as_ref()
                    .is_some_and(|u| network_origin(u).is_none()))
        {
            self.trusted = None;
        }
        let mut key = String::new();
        let mut expected = String::new();
        if let Ok(mut url) = Url::parse(address) {
            url.set_fragment(None);
            let origin = network_origin(&url);
            if load == Load::Declare {
                self.trusted = Some(url.clone());
            }
            if self.trusted.as_ref().is_some_and(|trusted| match &origin {
                Some(site) => network_origin(trusted).as_ref() == Some(site),
                None => load != Load::Page && &url == trusted,
            }) {
                expected = origin.map_or_else(|| url.to_string(), |o| o.ascii_serialization());
                // Only the main frame gets this commit's key. In particular,
                // WebKitGTK reports no frame on its script-message signal.
                let mut bytes = [0; 16];
                if getrandom::fill(&mut bytes).is_ok() {
                    let random = u128::from_ne_bytes(bytes);
                    key = format!("{random:032x}");
                    self.document = Some(Document {
                        url,
                        key: key.clone(),
                    });
                }
            }
        }
        format!(
            "this.__aluminiumBind?.('{}', {})",
            key,
            js_string(&expected)
        )
    }

    /// No current document (process exit or engine error page).
    pub fn clear(&mut self) {
        self.document = None;
    }

    /// Match an engine URL (WebView2 message source or WebKitGTK view URI).
    pub fn matches_url(&self, address: &str) -> bool {
        self.document.as_ref().is_some_and(|doc| {
            Url::parse(address).is_ok_and(|mut url| {
                url.set_fragment(None);
                match &network_origin(&doc.url) {
                    Some(origin) => network_origin(&url).as_ref() == Some(origin),
                    None => url == doc.url,
                }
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
            eprintln!(
                "aluminium: web message dropped (sender outside declared origin or document)"
            );
        }
        message
    }

    /// Check again inside the destination document. Script evaluation is
    /// asynchronous and a different document may be current by then.
    pub fn delivery(&self, message: &str) -> Option<String> {
        let Some(doc) = &self.document else {
            eprintln!(
                "aluminium: web message dropped (recipient outside declared origin or document)"
            );
            return None;
        };
        Some(format!(
            "if (this.__aluminiumDocument === '{}') {{ this.__aluminiumReceive({}); }}",
            doc.key,
            js_string(message)
        ))
    }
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
        b.commit("https://one.test/", Load::Declare);
        b.commit("https://two.test/", Load::Page);
        b.clear();
        b.commit("https://two.test/", Load::Restore);
        assert!(b.delivery("message").is_none());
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
        b.commit(url, Load::Declare);
        assert!(b.matches_frame("http", "[::1]", 50000));
        other.commit(url, Load::Declare);
        let late = posted(&b);
        assert_eq!(other.receive(true, &late), None);
        b.commit(url, Load::Page);
        assert_eq!(b.receive(true, &late), None);
        assert_eq!(b.receive(true, "hello"), None);
        b.clear();
        assert!(b.delivery("message").is_none());
    }
}
