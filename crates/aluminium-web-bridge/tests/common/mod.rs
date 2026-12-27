//! Run the same loopback navigations on each native engine.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub trait Browser {
    fn load(&mut self, url: String);
    fn script(&mut self, js: &str);
    fn post(&mut self, text: &'static str);
    fn pump(&mut self);
    fn failed(&self) -> bool;
    fn reload(&mut self);
    fn loaded(&mut self, name: &str);
    fn messages(&self) -> Vec<String>;
    fn received(&self) -> Vec<String>;
}

fn until(b: &mut impl Browser, mut done: impl FnMut(&mut dyn Browser) -> bool) {
    let start = Instant::now();
    while !done(b) {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out, page sent {:?}, received {:?}",
            b.messages(),
            b.received()
        );
        b.pump();
    }
}

struct Site(TcpListener);

impl Site {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        Site(listener)
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/{path}", self.0.local_addr().unwrap())
    }

    fn request(&self, b: &mut impl Browser, path: &str) -> TcpStream {
        let mut response = None;
        until(b, |_| {
            let Ok((mut stream, _)) = self.0.accept() else {
                return false;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 2048];
            let Ok(n) = stream.read(&mut bytes) else {
                return false;
            };
            if !bytes[..n].starts_with(format!("GET /{path} ").as_bytes()) {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                );
                return false;
            }
            response = Some(stream);
            true
        });
        response.unwrap()
    }
}

fn html(name: &str) -> String {
    format!(
        r#"<!doctype html><title>{name}</title><link rel="icon" href="data:,">
      <script>
        aluminium.onmessage = m => aluminium.postMessage('{name}:' + m);
        aluminium.postMessage('{name}');
      </script>"#
    )
}

fn respond(mut stream: TcpStream, body: &str) {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

pub fn split_response(b: &mut impl Browser) {
    let site = Site::new();
    b.load(site.url("split"));
    let mut stream = site.request(b, "split");
    b.post("waiting");
    let start = format!("<!--{}-->", " ".repeat(2000));
    let end = html("split");
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{start}", start.len() + end.len()).unwrap();
    stream.flush().unwrap();
    for _ in 0..10 {
        b.pump();
    }
    stream.write_all(end.as_bytes()).unwrap();
    drop(stream);
    b.loaded("split");
    until(b, |b| b.messages().len() >= 2);
    assert_eq!(b.messages(), ["split", "split:waiting"]);
    assert_eq!(b.received(), ["waiting"]);
}

pub fn sign_in(b: &mut impl Browser) {
    let app = Site::new();
    let login = Site::new();
    b.load(app.url("entry"));
    let mut response = app.request(b, "entry");
    b.post("first");
    write!(
        response,
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        login.url("login")
    )
    .unwrap();
    drop(response);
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
