// Only used by the probe on the revision that has a document binding.
// Never print the expression, its return value or a document key.
fn probe_bind(view: &ICoreWebView2, script: &str, phase: &str) {
    let mode = std::env::var("BIND_MODE").unwrap();
    trace::log(format_args!("bind phase={phase} mode={mode}"));
    if mode == "none" {
        return;
    }
    if mode == "current" {
        evaluate(view, script);
        return;
    }
    // Sample in the same evaluation. A separate ExecuteScript would
    // contaminate the control. The page also samples itself before jumping.
    let expression = format!(
        r#"{script}; void window.chrome.webview.postMessage({{
            probe: "after-{phase}", href: location.href, ms: performance.now(),
            isActive: navigator.userActivation.isActive,
            hasBeenActive: navigator.userActivation.hasBeenActive,
            bound: window.__aluminiumDocument?.length === 32
        }})"#
    );
    if mode == "observed" {
        evaluate(view, &expression);
        return;
    }
    assert_eq!(mode, "no-gesture");
    let params = wide(&format!(
        r#"{{"expression":{},"userGesture":false}}"#,
        aluminium_web_bridge::js_string(&expression)
    ));
    let done = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
        |result, json| {
            trace::log(format_args!(
                "Runtime.evaluate result={result:?} exception={}",
                json.contains("exceptionDetails")
            ));
            Ok(())
        },
    ));
    // SAFETY: on the view's thread, with both strings alive through the call.
    let sent = unsafe {
        view.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), PCWSTR(params.as_ptr()), &done)
    };
    if let Err(e) = sent {
        trace::log(format_args!("Runtime.evaluate request failed: {e}"));
    }
}
