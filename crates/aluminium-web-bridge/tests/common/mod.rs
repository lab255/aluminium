//! Run the same loopback navigations on each native engine.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub trait Browser {
    fn load(&mut self, url: String);
    fn script(&mut self, js: &str);
    /// As a click's handler would run it. Chromium ignores a navigation of
    /// the page's while one of the app's is under way, unless the user has
    /// just acted.
    fn script_as_user(&mut self, js: &str) {
        self.script(js);
    }
    fn post(&mut self, text: &'static str);
    fn pump(&mut self);
    fn failed(&self) -> bool;
    fn idle(&self) -> bool;
    fn reload(&mut self);
    fn loaded(&mut self, name: &str);
    fn messages(&self) -> Vec<String>;
    fn received(&self) -> Vec<String>;
    /// Where the browser stands, for the message of a wait that timed out.
    fn state(&self) -> String {
        format!("idle {}, failed {}", self.idle(), self.failed())
    }
}

#[track_caller]
fn until(b: &mut impl Browser, done: impl FnMut(&mut dyn Browser) -> bool) {
    if !within(b, done) {
        panic!("timed out: {}", what_is(b));
    }
}

/// Whether `done` holds in time.
fn within(b: &mut impl Browser, mut done: impl FnMut(&mut dyn Browser) -> bool) -> bool {
    let start = Instant::now();
    while !done(b) {
        if start.elapsed() >= Duration::from_secs(15) {
            return false;
        }
        b.pump();
    }
    true
}

fn what_is(b: &impl Browser) -> String {
    format!(
        "the page sent {:?} and received {:?}; {}",
        b.messages(),
        b.received(),
        b.state()
    )
}

pub(super) struct Site(TcpListener);

impl Site {
    pub(super) fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        Site(listener)
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("http://{}/{path}", self.0.local_addr().unwrap())
    }

    #[track_caller]
    pub(super) fn request(&self, b: &mut impl Browser, path: &str) -> TcpStream {
        let start = Instant::now();
        // What else came, for the message.
        let mut others: Vec<String> = Vec::new();
        let mut response = None;
        let came = within(b, |_| {
            let Ok((mut stream, _)) = self.0.accept() else {
                return false;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 2048];
            let n = match stream.read(&mut bytes) {
                Ok(n) => n,
                Err(e) => {
                    others.push(format!("{:?}: no request ({e})", start.elapsed()));
                    return false;
                }
            };
            if !bytes[..n].starts_with(format!("GET /{path} ").as_bytes()) {
                let line = String::from_utf8_lossy(&bytes[..n]);
                let line = line.lines().next().unwrap_or("closed");
                others.push(format!("{:?}: {line}", start.elapsed()));
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                );
                return false;
            }
            response = Some(stream);
            true
        });
        if !came {
            panic!(
                "the server got no GET /{path}, only {others:?}: {}",
                what_is(b)
            );
        }
        response.unwrap()
    }
}

pub(super) fn html(name: &str) -> String {
    format!(
        r#"<!doctype html><title>{name}</title><link rel="icon" href="data:,">
      <script>
        aluminium.onmessage = m => aluminium.postMessage('{name}:' + m);
        aluminium.postMessage('{name}');
      </script>"#
    )
}

pub(super) fn respond(stream: TcpStream, body: &str) {
    try_respond(stream, body).unwrap();
}

/// For a server of its own thread: the browser may have given up the
/// connection.
pub(super) fn try_respond(mut stream: TcpStream, body: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn split(b: &mut impl Browser, site: &Site, end: &str) {
    b.load(site.url("split"));
    let mut stream = site.request(b, "split");
    b.post("waiting");
    let start = format!("<!--{}-->", " ".repeat(2000));
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{start}", start.len() + end.len()).unwrap();
    stream.flush().unwrap();
    for _ in 0..10 {
        b.pump();
    }
    stream.write_all(end.as_bytes()).unwrap();
}

pub fn stalled_image(b: &mut impl Browser) {
    let site = Site::new();
    split(b, &site, &format!("{}<img src='/slow'>", html("early")));
    let _held = site.request(b, "slow");
    until(b, |b| !b.messages().is_empty());
    assert!(!b.idle());
    assert_eq!(b.messages(), ["early"]);
    assert!(
        b.received().is_empty(),
        "outgoing messages wait for load completion"
    );
}

pub fn split_response(b: &mut impl Browser) {
    split(b, &Site::new(), &html("split"));
    b.loaded("split");
    until(b, |b| b.messages().len() >= 2);
    assert_eq!(b.messages(), ["split", "split:waiting"]);
    assert_eq!(b.received(), ["waiting"]);
}

pub(super) fn redirect(mut response: TcpStream, url: &str) {
    write!(
        response,
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        url
    )
    .unwrap();
}

pub fn sign_in(b: &mut impl Browser) {
    let app = Site::new();
    let login = Site::new();
    b.load(app.url("entry"));
    let response = app.request(b, "entry");
    b.post("first");
    redirect(response, &login.url("login"));
    respond(login.request(b, "login"), &html("login"));
    b.loaded("login");
    b.script("aluminium.postMessage('signing in'), 'ok'");
    b.post("not for login");
    for _ in 0..10 {
        b.pump();
    }
    assert!(b.messages().is_empty());
    assert!(b.received().is_empty());
    b.script(&format!("location.href = '{}', 'ok'", app.url("home")));
    let response = app.request(b, "home");
    b.post("second");
    respond(response, &html("home"));
    b.loaded("home");
    until(b, |b| b.messages().len() >= 3);
    assert_eq!(b.received(), ["first", "second"]);
    assert_eq!(b.messages(), ["home", "home:first", "home:second"]);
}

pub fn leaving(b: &mut impl Browser) {
    let first = Site::new();
    b.load(first.url("editor"));
    respond(first.request(b, "editor"), &html("editor"));
    b.loaded("editor");
    until(b, |b| !b.messages().is_empty());
    let other = Site::new();
    b.script("addEventListener('pagehide', () => aluminium.postMessage('save')), 'ok'");
    // Schedule the save in the outgoing page. Some engines schedule
    // script evaluation requested during a load in the incoming page.
    b.script(&format!(
        "setTimeout(() => aluminium.postMessage('during navigation'), 250), location.href = '{}', 'ok'",
        other.url("away")
    ));
    let response = other.request(b, "away");
    // The server can hear of the navigation before the app does.
    until(b, |b| !b.idle());
    b.post("queued");
    until(b, |b| b.messages().len() >= 2);
    assert_eq!(b.messages(), ["editor", "during navigation"]);
    respond(response, &html("away"));
    b.loaded("away");
    b.script("aluminium.postMessage('from away'), 'ok'");
    b.post("to away");
    for _ in 0..10 {
        b.pump();
    }
    assert_eq!(b.messages(), ["editor", "during navigation", "save"]);
    assert!(b.received().is_empty());
}

pub fn failed_page(b: &mut impl Browser) {
    let site = Site::new();
    let address = site.0.local_addr().unwrap();
    let url = site.url("retry");
    drop(site);
    b.script(&format!("location.href = '{url}', 'ok'"));
    until(b, |b| b.failed());
    for _ in 0..10 {
        b.pump();
    }
    let site = Site(TcpListener::bind(address).unwrap());
    site.0.set_nonblocking(true).unwrap();
    b.reload();
    respond(site.request(b, "retry"), &html("retry"));
    b.loaded("retry");
    b.post("to retry");
    for _ in 0..10 {
        b.pump();
    }
    assert!(b.messages().is_empty());
    assert!(b.received().is_empty());
}

pub(super) fn show_first(b: &mut impl Browser) -> Site {
    let first = Site::new();
    b.load(first.url("first"));
    respond(first.request(b, "first"), &html("first"));
    b.loaded("first");
    until(b, |b| !b.messages().is_empty());
    first
}

pub(super) fn check_after_stop(b: &mut impl Browser) {
    until(b, |b| b.idle());
    b.post("after");
    for _ in 0..15 {
        b.pump();
    }
    assert!(b.received().is_empty(), "received {:?}", b.received());
    assert_eq!(b.messages(), ["first"]);
}

/// What waits for a page that has not come, or not finished, is not for the
/// page the app asks for next.
pub fn new_url(b: &mut impl Browser) {
    let _first = show_first(b);
    for (at, committed) in [false, true].into_iter().enumerate() {
        let (slow, next) = (Site::new(), Site::new());
        b.load(slow.url("slow"));
        let mut held = slow.request(b, "slow");
        if committed {
            // The page is there, but never finished.
            respond(held, &format!("{}<img src='/image'>", html("slow")));
            held = slow.request(b, "image");
            until(b, |b| b.messages().iter().any(|m| m == "slow"));
        }
        b.post("for slow");
        b.load(next.url("next"));
        b.post("for next");
        respond(next.request(b, "next"), &html("next"));
        b.loaded("next");
        until(b, |b| b.received().len() > at);
        for _ in 0..10 {
            b.pump();
        }
        assert_eq!(b.received(), vec!["for next"; at + 1]);
        drop(held);
    }
}

pub fn refused(b: &mut impl Browser) {
    let _first = show_first(b);
    let second = Site::new();
    let address = second.url("refused");
    drop(second);
    b.load(address);
    until(b, |b| b.failed());
    check_after_stop(b);
}

pub fn no_content(b: &mut impl Browser) {
    let first = show_first(b);
    let second = Site::new();
    // Start the second load, then let the first page navigate to a 204.
    b.script_as_user("setTimeout(() => location.href = '/stop', 750), 'ok'");
    b.load(second.url("second"));
    let _pending = second.request(b, "second");
    b.post("waiting");
    let mut stop = first.request(b, "stop");
    stop.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
        .unwrap();
    drop(stop);
    check_after_stop(b);
}
