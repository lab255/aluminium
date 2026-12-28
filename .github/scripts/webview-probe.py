"""Instrument two pinned, disposable Windows builds. Run only the two named tests."""
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
WIN = Path("crates/aluminium-windows/src/win32")
TESTS = WIN / "tests_web_view.rs"
VIEW = WIN / "web_view.rs"
SCRIPT = "a_script_navigation_is_asked_about_as_other"
DATA = "the_app_can_exchange_messages_with_its_data_document"
HEAD = (Path("crates/aluminium-web-bridge") / "src/lib.rs").exists()
BINARY = Path("probe-executable.txt")


def edit(text, anchor, replacement):
    if text.count(anchor) != 1:
        raise ValueError(f"expected a single match for {anchor!r}")
    return text.replace(anchor, replacement)


def instrument_view(text):
    def before(anchor, extra):
        nonlocal text
        text = edit(text, anchor, extra + "\n    " + anchor)

    text += "\nmod trace {\n" + (HERE / "webview-trace.rs").read_text() + "\n}\n"
    before("web.env = Env::Ready(env.clone());", """
        let mut version = PWSTR::null();
        // SAFETY: the environment supplies a CoTaskMem string.
        let result = unsafe { env.BrowserVersionString(&mut version) };
        eprintln!("WebView2 {:?} {result:?}", take_string(version));""")
    before("let url_w = wide(&url);", 'trace::log(format_args!("Navigate {url:?} request={request}"));')
    anchor = "let _ = args.Uri(&mut uri);\n        let _ = args.NavigationId(&mut navigation);"
    text = edit(text, anchor, """let result = args.Uri(&mut uri);
        trace::log(format_args!("NavigationStarting Uri result={result:?} null={}", uri.is_null()));
        let _ = args.NavigationId(&mut navigation);""")
    before("// The host's own navigation (the app's `Url`)?",
           "trace::starting(shared, id, navigation, &uri, user.as_bool(), redirected.as_bool());")
    before("if let Some(pos) = v.find_request(&uri) {",
           'trace::log(format_args!("matched host request={:?}", v.find_request(&uri)));')
    anchor = "let _ = args.IsErrorPage(&mut error_page);\n        let _ = args.NavigationId(&mut navigation);\n    }"
    text = edit(text, anchor, anchor + """
    trace::event(shared, id, Some(navigation), "ContentLoading",
        format_args!("IsErrorPage={}", error_page.as_bool()));""")
    before("if new_document.as_bool() {", """
    trace::event(shared, id, None, "SourceChanged",
        format_args!("IsNewDocument={}", new_document.as_bool()));""")
    before("let mut failure = None;", """
    trace::event(shared, id, Some(navigation), "NavigationCompleted",
        format_args!("IsSuccess={} web_error={} HTTP={http_status}", success.as_bool(), status.0));""")
    before("let received = json", """
    if json.contains("probe") {
        trace::log(format_args!("page {json}"));
    }""")
    before("if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_ok() {", """
    let mut sender = PWSTR::null();
    // SAFETY: the event supplies a CoTaskMem string.
    let result = unsafe { args.Source(&mut sender) };
    trace::log(format_args!("WebMessageReceived Source={:?} {result:?}", take_string(sender)));""")
    if HEAD:
        text += (HERE / "webview-bind.rs").read_text()
        before("let script = v.bridge.commit(&url, load);",
               'trace::log(format_args!("commit load={load:?} url={url:?}"));')
        before("v.bridge.incoming(sender, &text)",
               'trace::log(format_args!("sender_matches={sender} announcement={}", text.is_empty()));')
        text = edit(text, "        evaluate(&webview, &script);\n        went_to",
                    '        probe_bind(&webview, &script, "commit");\n        went_to')
        text = edit(text, "evaluate(&view, &script);", 'probe_bind(&view, &script, "announcement");')
        text = edit(text, "for script in scripts {\n            evaluate(&webview, &script);", """
        for script in scripts {
            if script.starts_with("this.__aluminiumBind") {
                probe_bind(&webview, &script, "finish");
            } else {
                evaluate(&webview, &script);
            }""")
    return text


# The page samples activation itself. Never call ExecuteScript to inspect
# the jump page. The request is still refused and the original assertions run.
JUMP = r'''r#"<!doctype html><title>jump</title><script>
  function sample(probe) {
    window.chrome.webview.postMessage({
      probe, href: location.href, ms: performance.now(),
      isActive: navigator.userActivation.isActive,
      hasBeenActive: navigator.userActivation.hasBeenActive,
      bound: window.__aluminiumDocument?.length === 32
    });
  }
  setTimeout(function () { sample("before-timer-navigation"); location.href = 'c.html'; }, 200);
  sample("inline");
  addEventListener("load", () => sample("load"));
  setTimeout(() => sample("150ms"), 150);
  for (const type of ["pointerdown", "click", "keydown"])
    addEventListener(type, e => sample(type + " trusted=" + e.isTrusted), true);
</script>"#'''


def instrument_tests(text):
    if not HEAD:
        # Main predates the data test. Run the very same test there.
        current = (HERE.parent.parent / TESTS).read_text()
        start = current.index(f"#[test]\nfn {DATA}()")
        text += "\n" + current[start:current.index("\n}", start)+2] + "\n"
    start = text.index('"<!doctype html><title>jump</title>')
    end = text.index('</script>"', start) + len('</script>"')
    original = text[start:end]
    text = edit(text, original, 'if std::env::var_os("PLAIN_TIMER").is_some() { '
                + original + ' } else { ' + JUMP + ' }')
    text = edit(text, '    p.run(move || url.set(jump.clone()));', '''
    if std::env::var_os("PRIOR_CLICK").is_some() {
        // A separate control: one real click in a.html before the same test.
        p.driver.web_click(p.id, "field").expect("click field");
        p.settle(Duration::from_millis(100));
        eprintln!("prior field click count={}", p.js("String(window.clicks)"));
    }
    p.run(move || url.set(jump.clone()));''')
    text = edit(text, '    assert!(url.ends_with("/c.html"), "{url}");',
                '    eprintln!("timer policy url={url:?} kind={kind:?}");\n    assert!(url.ends_with("/c.html"), "{url}");')
    # Bound only the probe. Keep the original URL and exchange assertions.
    text = edit(text, "let loaded = self.driver.pump_until(WAIT, |d| {",
                """let limit = if name.starts_with("data:") { Duration::from_secs(4) } else { WAIT };
        let loaded = self.driver.pump_until(limit, |d| {""")
    anchor = '        assert!(\n            loaded,\n            "{name} did not load: {:?}",'
    text = edit(text, anchor, r'''
        if name.starts_with("data:") {
            eprintln!("data wait_loaded={loaded} idle={} Source={:?} failures={} navigated={:?}",
                self.driver.web_view_idle(id), self.driver.web_view_url(id),
                self.driver.web_view_failures_reported(id), self.seen.navigated.borrow());
            let state = self.driver.evaluate_js(id, r#"({
                href:location.href, documentURI:document.documentURI, ready:document.readyState,
                body:document.body?.textContent, api:typeof window.aluminium,
                bound:window.__aluminiumDocument?.length === 32
            })"#, Duration::from_secs(2));
            eprintln!("data DOM={state:?}");
            if !loaded {
                // Independently exercise both directions before the assertion fails.
                let send = self.driver.evaluate_js(id, "aluminium.postMessage('from data'), 'ok'",
                    Duration::from_secs(2));
                let handle = self.handle.clone();
                self.run(move || eprintln!("data post_message accepted={}", handle.post_message("from app")));
                self.settle(Duration::from_millis(800));
                eprintln!("data page send={send:?} app received={:?} page received={:?}",
                    self.seen.messages.borrow(), self.driver.page_messages(id));
            }
        }
''' + anchor)
    return text


def prepare():
    view = instrument_view(VIEW.read_text())
    tests = instrument_tests(TESTS.read_text())
    VIEW.write_text(view)
    TESTS.write_text(tests)


def build():
    prepare()
    cmd = ["cargo", "test", "--locked", "-j2", "-p", "aluminium-windows",
           "--lib", "--no-run", "--message-format=json-render-diagnostics"]
    output = subprocess.check_output(cmd, encoding="utf-8")
    binaries = [o["executable"] for o in map(json.loads, output.splitlines())
                if o.get("executable") and o["target"]["name"] == "aluminium_windows"]
    binary, = binaries
    BINARY.write_text(binary)


def run():
    exe = BINARY.read_text()
    modes = ["current", "none", "no-gesture"] if HEAD else ["main"]
    results = {}

    def trial(test, mode, i, control="normal"):
        key = (test, mode, control)
        counts = results.setdefault(key, [0, 0])
        env = dict(os.environ, BIND_MODE=mode)
        if control != "normal":
            env[control] = "1"
        print(f"--- {test} mode={mode} control={control} trial={i} ---", flush=True)
        cmd = [exe, "--exact", "win32::tests_web_view::"+test, "--nocapture", "--test-threads=1"]
        try:
            result = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    encoding="utf-8", errors="replace", timeout=45)
        except subprocess.TimeoutExpired as exc:
            print((exc.output or b"").decode(errors="replace"), "process timed out", flush=True)
            counts[1] += 1
            return
        print(result.stdout, flush=True)
        counts[int(result.returncode != 0 or "1 passed; 0 failed" not in result.stdout)] += 1

    # Fixed sample sizes, no retries. Interleave modes to reduce ordering bias.
    for i in range(20):
        for mode in modes[i % len(modes):] + modes[:i % len(modes)]:
            trial(SCRIPT, mode, i+1)
    for i in range(3):
        trial(SCRIPT, modes[0], i+1, "PLAIN_TIMER")
        trial(SCRIPT, modes[0], i+1, "PRIOR_CLICK")
        if HEAD:
            trial(SCRIPT, "observed", i+1)
        trial(DATA, modes[0], i+1)
    for (name, mode, control), (passed, failed) in results.items():
        print(f"{name} mode={mode} control={control}: {passed} passed, {failed} failed")
    sys.exit(int(any(failed for passed, failed in results.values())))


if __name__ == "__main__":
    {"prepare": prepare, "build": build, "run": run}[sys.argv[1]]()
