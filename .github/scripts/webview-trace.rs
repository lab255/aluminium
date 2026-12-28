// Included only in the CI probe's disposable source tree.
use super::*;

thread_local! {
    static START: Instant = Instant::now();
    // Only NavigationStarting supplies the URI and both flags. The probe
    // drives a single view and no overlapping navigations.
    static STARTS: std::cell::RefCell<std::collections::BTreeMap<u64, String>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

pub(super) fn log(args: std::fmt::Arguments<'_>) {
    START.with(|t| eprintln!("+{:5}ms {args}", t.elapsed().as_millis()));
}

pub(super) fn starting(
    shared: &Shared,
    id: WidgetId,
    nav: u64,
    uri: &str,
    user: bool,
    redirect: bool,
) {
    let fields = format!("uri={uri:?} IsUserInitiated={user} IsRedirected={redirect}");
    STARTS.with(|map| map.borrow_mut().insert(nav, fields));
    event(
        shared,
        id,
        Some(nav),
        "NavigationStarting",
        format_args!(""),
    );
}

pub(super) fn event(
    shared: &Shared,
    id: WidgetId,
    nav: Option<u64>,
    name: &str,
    details: std::fmt::Arguments<'_>,
) {
    let web = shared.appliance.web.borrow();
    let Some(v) = web.views.get(&id.0) else {
        return;
    };
    let correlated = nav.or(v.current);
    let fields = STARTS.with(|map| correlated.and_then(|n| map.borrow().get(&n).cloned()));
    let mut raw = PWSTR::null();
    // SAFETY: live view on its owning thread. Read the HRESULT as well as
    // the string, since source() maps a null pointer to the empty string.
    let result = v.webview.as_ref().map(|w| unsafe { w.Source(&mut raw) });
    let null = raw.is_null();
    let source = take_string(raw);
    log(format_args!(
        "{name} id={nav:?} current={:?} start=[{}] Source={source:?} null={null} result={result:?} pending={} committed={} has_page={} failed={} {details}",
        v.current, fields.as_deref().unwrap_or("no matching start"), v.host_requests.len(),
        v.committed, v.has_page, v.failed
    ));
}
