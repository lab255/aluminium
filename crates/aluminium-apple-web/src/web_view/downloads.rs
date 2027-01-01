//! WKDownload holds its delegate weakly. The web view retains the delegate,
//! which holds every live transfer through its last callback. Remove it
//! before cancelling or answering with nil. Either can end without a callback.
use super::*;
use aluminium_core::protocol::{
    DownloadsMissed, DownloadsMissedReason as Missed, WebDownloadAnswer, WebDownloadChange,
    WebDownloadFailure as Failure, WebDownloadRequest, WebDownloadState as State,
};
use aluminium_core::tree::NativePath;
use objc2::Message;
use objc2_foundation::{NSHTTPURLResponse, NSProgress, NSTimer};
use objc2_web_kit::WKFrameInfo;
use std::{
    collections::{HashMap, VecDeque},
    ptr::NonNull,
};

pub type FileError = (Failure, String);

/// A private, initially absent file. Dropping this object cleans up the
/// staging directory, including after cancellation or a failed installation.
pub trait DownloadTarget {
    fn url(&self) -> &NSURL;
    fn low_space(&self) -> bool {
        false
    }
    fn insufficient_space(&self, _size: Option<u64>) -> bool {
        self.low_space()
    }
    fn finish(&self) -> Result<(), FileError>;
}

#[derive(Default)]
pub(super) struct Transfers {
    pub(super) next: u64,
    // WebKit can ask about a whole batch before converting any of it.
    // It can also silently discard an action, particularly before macOS 27.
    // Never keep that action (and thus its slot) alive ourselves.
    reservations: Vec<Rc<Reservation>>,
    main_click: Weak<Reservation>,
    // What WebKit was allowed to start and has not yet. Outlives its
    // reservation, which another click or another page may take.
    allowed: VecDeque<Rc<Allowed>>,
    // To be reported within `LATE`, one entry for each reason.
    missed: Vec<DownloadsMissed>,
    pub(super) missed_reported: u64,
    pub(super) ended: u64,
    pub(super) live: HashMap<u64, Transfer>,
}
struct Reservation {
    policy: objc2::rc::Weak<AnyObject>,
    trusted: bool,
}
struct Allowed {
    policy: objc2::rc::Weak<AnyObject>,
    file: File,
}
/// What the app hears of a file that never comes.
#[derive(Clone)]
struct File {
    url: String,
    origin: Option<String>,
    trusted: bool,
}

pub(super) struct Transfer {
    engine: Retained<WKDownload>,
    origin: Option<String>,
    trusted_frame: Option<(String, String, isize)>,
    size: Option<u64>,
    pending: Option<RcBlock<dyn Fn(*mut NSURL)>>,
    running: Option<(NativePath, Box<dyn DownloadTarget>)>,
    timer: Option<Retained<NSTimer>>,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
        if let Some(answer) = self.pending.take() {
            answer.call((std::ptr::null_mut(),));
        }
    }
}
impl Transfer {
    fn cancel(self) {
        // SAFETY: the engine has no further decisions to make. An outstanding
        // destination callback is answered with nil in Drop instead.
        unsafe {
            self.engine.setDelegate(None);
            if self.pending.is_none() {
                self.engine.cancel(None);
            }
        }
    }
}
impl Transfers {
    fn reserve(&mut self, policy: &AnyObject, trusted: bool) -> Weak<Reservation> {
        let slot = Rc::new(Reservation {
            policy: objc2::rc::Weak::new(policy),
            trusted,
        });
        let ticket = Rc::downgrade(&slot);
        self.reservations.push(slot);
        ticket
    }

    fn expire(&mut self, slot: &Rc<Reservation>) {
        self.reservations.retain(|r| !Rc::ptr_eq(r, slot));
    }

    fn converted(&mut self, policy: &AnyObject) -> Option<bool> {
        let index = self
            .reservations
            .iter()
            .position(|r| r.policy.load().is_some_and(|p| std::ptr::eq(&*p, policy)))?;
        Some(self.reservations.swap_remove(index).trusted)
    }

    /// WebKit has started what `policy` allowed, or we refuse it now.
    fn started(&mut self, policy: &AnyObject) {
        let started = |a: &Rc<Allowed>| a.policy.load().is_some_and(|p| std::ptr::eq(&*p, policy));
        if let Some(index) = self.allowed.iter().position(started) {
            self.allowed.remove(index);
        }
    }

    /// Whether WebKit has not started `file` in its time.
    fn forget(&mut self, file: &Rc<Allowed>) -> bool {
        let index = self.allowed.iter().position(|a| Rc::ptr_eq(a, file));
        index.is_some_and(|i| self.allowed.remove(i).is_some())
    }

    /// Count a file that never comes. True for the first of its reason since
    /// the last report.
    fn miss(&mut self, reason: Missed, file: File) -> bool {
        let File {
            url,
            origin,
            trusted,
        } = file;
        let before = self.missed.iter().position(|m| m.reason == reason);
        let count = match before {
            Some(i) => self.missed.remove(i).count.saturating_add(1),
            None => 1,
        };
        self.missed.push(DownloadsMissed {
            reason,
            count,
            url,
            origin,
            trusted,
        });
        before.is_none()
    }

    /// What is to be reported for `reason`.
    fn take_missed(&mut self, reason: Missed) -> Option<DownloadsMissed> {
        let index = self.missed.iter().position(|m| m.reason == reason)?;
        Some(self.missed.remove(index))
    }

    pub(super) fn slots_used(&mut self) -> usize {
        self.reservations.retain(|r| r.policy.load().is_some());
        self.live.len() + self.reservations.len()
    }

    fn number(&self, engine: &WKDownload) -> Option<u64> {
        self.live
            .iter()
            .find_map(|(&n, t)| std::ptr::eq(&*t.engine, engine).then_some(n))
    }
}

// Before macOS 27 WebKit can keep all the actions alive but convert only
// the last click in the main frame. Refusing that click would lose the
// whole batch. Retire its predecessor before checking the new click's
// own limits. The host counts slots across views, so release the borrow.
fn reserve_slot(
    downloads: &std::cell::RefCell<Transfers>,
    policy: &AnyObject,
    trusted: bool,
    replaces_main_click: bool,
    has_room: impl FnOnce() -> bool,
) -> Option<Weak<Reservation>> {
    if replaces_main_click {
        let mut table = downloads.borrow_mut();
        if let Some(previous) = table.main_click.upgrade() {
            table.expire(&previous);
        }
    }
    if !has_room() {
        return None;
    }
    let mut table = downloads.borrow_mut();
    let ticket = table.reserve(policy, trusted);
    if replaces_main_click {
        table.main_click = ticket.clone();
    }
    Some(ticket)
}

// Count every conversion, including any refused after shutdown. Release
// the table borrow before the host counts slots across all its views.
fn claim_slot(
    downloads: &std::cell::RefCell<Transfers>,
    policy: &AnyObject,
    running: bool,
    trusted: bool,
    has_room: impl FnOnce() -> bool,
) -> Option<u64> {
    let (number, reserved) = {
        let mut table = downloads.borrow_mut();
        table.next += 1;
        (table.next, table.converted(policy))
    };
    (running && (reserved == Some(trusted) || has_room())).then_some(number)
}

pub(super) fn attachment(response: &WKNavigationResponse) -> bool {
    // SAFETY: reading the response during the main-thread policy callback.
    let res = unsafe { response.response() };
    res.downcast_ref::<NSHTTPURLResponse>()
        .and_then(|http| http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition")))
        .is_some_and(|v| {
            v.to_string()
                .split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("attachment"))
        })
}

// The address at destination time is the final response after redirects.
// Local exports keep the identity of their creator. A network response
// also needs the same origin as the trusted initiating document.
fn response_source(address: &str, source: Option<String>, trusted: bool) -> (Option<String>, bool) {
    let Ok(url) = url::Url::parse(address) else {
        return (None, false);
    };
    match url.scheme() {
        "blob" | "data" => (source, trusted),
        "file" => (Some("file://".into()), false),
        "http" | "https" => {
            let origin = url.origin();
            let same = source
                .and_then(|s| url::Url::parse(&s).ok())
                .is_some_and(|s| s.origin() == origin);
            (Some(origin.ascii_serialization()), trusted && same)
        }
        _ => (None, false),
    }
}

#[derive(Default, Clone)]
struct DownloadSource {
    origin: Option<String>,
    trusted_frame: Option<(String, String, isize)>,
}

/// As much of `url` as the core passes on.
fn file(url: Option<Retained<NSURL>>, source: Option<String>, trusted: bool) -> File {
    let url = url.map(|u| url_string(&u)).unwrap_or_default();
    let (origin, trusted) = response_source(&url, source, trusted);
    File {
        url: url.chars().take(2048).collect(),
        origin,
        trusted,
    }
}

fn action_file(action: &WKNavigationAction, source: DownloadSource) -> File {
    // SAFETY: plain property reads in the main-thread delegate callback.
    let url = unsafe { action.request() }.URL();
    file(url, source.origin, source.trusted_frame.is_some())
}

fn response_file(response: &WKNavigationResponse) -> File {
    // SAFETY: plain property reads in the main-thread delegate callback.
    file(unsafe { response.response() }.URL(), None, false)
}

fn action_frames(action: &WKNavigationAction) -> (Option<Retained<WKFrameInfo>>, bool) {
    // SAFETY: plain property reads in the main-thread delegate callback.
    unsafe {
        (
            action.sourceFrame(),
            action.targetFrame().is_none_or(|frame| frame.isMainFrame()),
        )
    }
}

/// Of the clicks a page makes in one turn, WebKit starts only the last before
/// macOS 27 (measured on 15.8 and 26.7) and can start each from 27 on.
/// Nothing older than 15 is measured. If each click starts there too, those
/// above the limit are cancelled when they start: `claim_slot` counts again.
fn only_the_last_click_starts() -> bool {
    cfg!(target_os = "macos") && !objc2::available!(macos = 27)
}

impl WebDelegate {
    pub(super) fn downloads_enabled(&self) -> bool {
        self.ivars()
            .host
            .upgrade()
            .is_some_and(|h| h.downloads_enabled())
    }
    fn trusts_frame(&self, scheme: &str, host: &str, port: isize) -> bool {
        self.with_web(|web| {
            web.bridge.trusted_document() && web.bridge.matches_frame(scheme, host, port)
        })
        .unwrap_or(false)
    }
    fn has_room(&self, trusted: bool) -> bool {
        let ivars = self.ivars();
        ivars
            .host
            .upgrade()
            .is_some_and(|host| host.can_begin_download(ivars.id, trusted))
    }

    /// `trusted` is for the limit. What the app is told of `file` can be more.
    fn reserve(
        &self,
        policy: &AnyObject,
        trusted: bool,
        replaces_main_click: bool,
        file: File,
    ) -> bool {
        let Some(ticket) = reserve_slot(
            &self.ivars().downloads,
            policy,
            trusted,
            replaces_main_click,
            || self.has_room(trusted),
        ) else {
            self.miss(Missed::Limit, file);
            return false;
        };
        let allowed = Rc::new(Allowed {
            policy: objc2::rc::Weak::new(policy),
            file,
        });
        let waiting = Rc::downgrade(&allowed);
        let mut table = self.ivars().downloads.borrow_mut();
        table.allowed.push_back(allowed);
        drop(table);
        // A second click or frame removal can leave an action alive
        // indefinitely without converting it. Give queued conversions a
        // further run-loop turn even if the main thread was busy for the
        // entire timeout. A later callback must obtain capacity anew.
        let delegate = objc2::rc::Weak::new(self);
        after(Duration::from_secs(2), move || {
            // Both have gone if WebKit has started it.
            let (slot, file) = (ticket.upgrade(), waiting.upgrade());
            if slot.is_none() && file.is_none() {
                return;
            }
            let delegate = delegate.clone();
            after(LATE, move || {
                let Some(delegate) = delegate.load() else {
                    return;
                };
                let mut table = delegate.ivars().downloads.borrow_mut();
                if let Some(slot) = &slot {
                    table.expire(slot);
                }
                let dropped = file.as_ref().filter(|file| table.forget(file));
                drop(table);
                if let Some(dropped) = dropped {
                    delegate.miss(Missed::Dropped, dropped.file.clone());
                }
            });
        });
        true
    }

    /// Report `file` to the core, with the others of the next 100 ms: a page
    /// can click ten thousand times.
    fn miss(&self, reason: Missed, file: File) {
        // Nobody hears of what quitting refuses.
        if !self.downloads_enabled() || !self.ivars().downloads.borrow_mut().miss(reason, file) {
            return;
        }
        let delegate = objc2::rc::Weak::new(self);
        after(LATE, move || {
            let Some(delegate) = delegate.load() else {
                return;
            };
            let missed = delegate.ivars().downloads.borrow_mut().take_missed(reason);
            if let Some(missed) = missed.map(Box::new) {
                delegate.ivars().downloads.borrow_mut().missed_reported += 1;
                delegate.tell(|host, id| {
                    host.report_when_idle(Event::WebDownloadsMissed { id, missed });
                });
            }
        });
    }

    pub(super) fn clear_reservations(&self) {
        self.ivars().downloads.borrow_mut().reservations.clear();
    }

    fn download_source(&self, frame: Option<&WKFrameInfo>, main_target: bool) -> DownloadSource {
        let Some(frame) = frame else {
            return DownloadSource::default();
        };
        let (scheme, host, port) = frame_origin(frame);
        if scheme != "file" && (scheme.is_empty() || host.is_empty()) {
            return DownloadSource::default();
        }
        let port_text = if port > 0 {
            format!(":{port}")
        } else {
            String::new()
        };
        // WebKit can name the embedding page as the origin of a child
        // frame's attachment. It cannot vouch for that frame.
        // SAFETY: reading the initiating frame on the main thread.
        let trusted = main_target
            && unsafe { frame.isMainFrame() }
            && self.trusts_frame(&scheme, &host, port);
        DownloadSource {
            origin: Some(format!("{scheme}://{host}{port_text}")),
            trusted_frame: trusted.then_some((scheme, host, port)),
        }
    }

    fn action_source(&self, action: &WKNavigationAction) -> DownloadSource {
        let (frame, main) = action_frames(action);
        let mut source = self.download_source(frame.as_deref(), main);
        // Only a local export or a same-origin request can use a trusted
        // slot. The final response is checked again after redirects.
        if source.trusted_frame.is_some() {
            // SAFETY: reading the action in the delegate callback.
            let url = unsafe { action.request() }
                .URL()
                .map(|u| url_string(&u))
                .unwrap_or_default();
            if !response_source(&url, source.origin.clone(), true).1 {
                source.trusted_frame = None;
            }
        }
        source
    }

    pub(super) fn reserve_action(&self, action: &WKNavigationAction) -> bool {
        // Only the main frame has a stable identity across callbacks.
        // Distinct subframes and new windows must never take one another's
        // slots.
        // SAFETY: reading the action in the main-thread policy callback.
        let replaces_main_click = only_the_last_click_starts()
            && unsafe {
                action.shouldPerformDownload()
                    && action.sourceFrame().is_some_and(|f| f.isMainFrame())
                    && action.targetFrame().is_some_and(|f| f.isMainFrame())
            };
        let source = self.action_source(action);
        let trusted = source.trusted_frame.is_some();
        self.reserve(
            action,
            trusted,
            replaces_main_click,
            action_file(action, source),
        )
    }

    pub(super) fn reserve_response(&self, response: &WKNavigationResponse) -> bool {
        // isForMainFrame names only the target. An iframe can navigate
        // _top, and WebKit exposes no initiating frame at response policy.
        self.reserve(response, false, false, response_file(response))
    }

    pub(super) fn begin_action_download(&self, engine: &WKDownload, action: &WKNavigationAction) {
        let source = self.action_source(action);
        let file = action_file(action, source.clone());
        self.begin_download(engine, action, source.trusted_frame.is_some(), source, file);
    }

    pub(super) fn begin_response_download(
        &self,
        engine: &WKDownload,
        response: &WKNavigationResponse,
    ) {
        // At this point WebKit may know the initiator for the app's
        // destination question. It cannot upgrade the slot for admission.
        // Never attribute a subframe's attachment to its embedding page.
        // SAFETY: reading the main-thread response and checking availability.
        let main = unsafe { response.isForMainFrame() };
        let frame: Option<Retained<WKFrameInfo>> =
            if main && engine.respondsToSelector(objc2::sel!(originatingFrame)) {
                unsafe { msg_send![engine, originatingFrame] }
            } else {
                None
            };
        self.begin_download(
            engine,
            response,
            false,
            self.download_source(frame.as_deref(), main),
            response_file(response),
        );
    }

    fn begin_download(
        &self,
        engine: &WKDownload,
        policy: &AnyObject,
        trusted: bool,
        source: DownloadSource,
        file: File,
    ) {
        self.ivars().downloads.borrow_mut().started(policy);
        // Quit can race conversion. An expired or downgraded reservation
        // must pass the same limit as a fresh policy before it can start.
        let Some(n) = claim_slot(
            &self.ivars().downloads,
            policy,
            self.downloads_enabled(),
            trusted,
            || self.has_room(trusted),
        ) else {
            // SAFETY: no delegate or destination decision is installed.
            unsafe { engine.cancel(None) };
            self.miss(Missed::Limit, file);
            return;
        };
        let DownloadSource {
            origin,
            trusted_frame,
        } = source;
        {
            let mut table = self.ivars().downloads.borrow_mut();
            table.live.insert(
                n,
                Transfer {
                    engine: engine.retain(),
                    origin,
                    trusted_frame,
                    size: None,
                    pending: None,
                    running: None,
                    timer: None,
                },
            );
        }
        // SAFETY: the web view owns this delegate until destroy.
        unsafe {
            engine.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
    }
    pub(super) fn destination_requested(
        &self,
        engine: &WKDownload,
        response: &NSURLResponse,
        name: &NSString,
        handler: &DynBlock<dyn Fn(*mut NSURL)>,
    ) {
        let mut table = self.ivars().downloads.borrow_mut();
        let Some(download) = table.number(engine) else {
            drop(table);
            handler.call((std::ptr::null_mut(),));
            return;
        };
        let transfer = table.live.get_mut(&download).unwrap();
        transfer.pending = Some(handler.copy());
        let size = response.expectedContentLength().try_into().ok();
        transfer.size = size;
        let origin = transfer.origin.clone();
        let frame = transfer.trusted_frame.take();
        drop(table);
        // The declaration or committed page can change while waiting for
        // the server. A new grant cannot upgrade an untrusted initiator.
        let trusted =
            frame.is_some_and(|(scheme, host, port)| self.trusts_frame(&scheme, &host, port));
        let user_initiated = engine
            .respondsToSelector(objc2::sel!(isUserInitiated))
            .then(|| {
                // SAFETY: checked availability on the object above.
                unsafe { engine.isUserInitiated() }
            });
        let url = response.URL().map(|v| url_string(&v)).unwrap_or_default();
        let (origin, trusted) = response_source(&url, origin, trusted);
        let event = WebDownloadRequest {
            id: self.ivars().id,
            download,
            url,
            name: page_text(name),
            mime: response
                .MIMEType()
                .map(|s| page_text(&s))
                .unwrap_or_default(),
            size,
            origin,
            trusted,
            user_initiated,
        };
        self.dispatch(|_| Event::WebDownloadRequested(Box::new(event)));
    }
    pub(super) fn download_ended(&self, engine: &WKDownload, error: Option<&NSError>) {
        let mut table = self.ivars().downloads.borrow_mut();
        let Some(n) = table.number(engine) else {
            return;
        };
        let mut item = table.live.remove(&n).unwrap();
        drop(table);
        let result = complete(item.running.take(), item.size, error);
        let asked = item.pending.is_some() || item.timer.is_some();
        drop(item);
        if asked {
            self.changed(n, result.unwrap_or_else(failed));
        }
    }
    fn changed(&self, download: u64, state: State) {
        self.ivars().downloads.borrow_mut().ended += 1;
        // Answers and cancellation can run while applying a core batch.
        self.tell(|host, id| {
            host.report_when_idle(Event::WebDownloadChanged(WebDownloadChange {
                id,
                download,
                state,
            }))
        });
    }
    pub(super) fn cancel_pending_headers(&self) {
        self.clear_reservations();
        // Only these transfers are invisible to the core. Once the app
        // has a request, its decision survives a page change.
        let items: Vec<_> = self
            .ivars()
            .downloads
            .borrow_mut()
            .live
            .extract_if(|_, t| t.pending.is_none() && t.running.is_none())
            .collect();
        for (_, t) in items {
            t.cancel();
        }
    }
    /// The view goes, or the app quits: nothing more is reported.
    pub(super) fn cancel_downloads(&self) {
        self.clear_reservations();
        let mut table = self.ivars().downloads.borrow_mut();
        table.allowed.clear();
        table.missed.clear();
        drop(table);
        let items = std::mem::take(&mut self.ivars().downloads.borrow_mut().live);
        for (_, t) in items {
            t.cancel();
        }
    }
    fn progress_timer(&self, n: u64, engine: &WKDownload) -> Retained<NSTimer> {
        // SAFETY: WKDownload conforms to NSProgressReporting. Its progress
        // object can be polled on the main thread.
        let progress: Retained<NSProgress> = unsafe { msg_send![engine, progress] };
        let host = self.ivars().host.clone();
        let id = self.ivars().id;
        let delegate = objc2::rc::Weak::new(self);
        let previous = std::cell::Cell::new(None);
        let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
            let Some(host) = host.upgrade() else { return };
            let Some(delegate) = delegate.load() else {
                return;
            };
            // WebKit need not know the length or update NSProgress for
            // a streamed response. Check on the timer even in that case.
            let mut table = delegate.ivars().downloads.borrow_mut();
            let Some(item) = table.live.get(&n) else {
                return;
            };
            if item
                .running
                .as_ref()
                .is_some_and(|(_, file)| file.low_space())
            {
                let item = table.live.remove(&n).unwrap();
                drop(table);
                item.cancel();
                delegate.changed(n, failed(no_space()));
                return;
            }
            drop(table);
            let received = progress.completedUnitCount().max(0) as u64;
            let total = progress.totalUnitCount().try_into().ok();
            if previous.replace(Some((received, total))) != Some((received, total)) {
                host.report_when_idle(Event::WebDownloadChanged(WebDownloadChange {
                    id,
                    download: n,
                    state: State::Running { received, total },
                }));
            }
        });
        // SAFETY: created, fired and invalidated on the main run loop.
        unsafe {
            let t = NSTimer::timerWithTimeInterval_repeats_block(0.1, true, &tick);
            NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
            t
        }
    }
}

fn complete(
    running: Option<(NativePath, Box<dyn DownloadTarget>)>,
    size: Option<u64>,
    error: Option<&NSError>,
) -> Result<State, FileError> {
    if let Some(err) = error {
        let low_space = running.as_ref().is_some_and(|(_, file)| {
            if err.code() == -999 && err.domain().to_string() == "NSURLErrorDomain" {
                file.insufficient_space(size)
            } else {
                file.low_space()
            }
        });
        Err(if low_space {
            no_space()
        } else {
            file_error(err)
        })
    } else if let Some((path, file)) = running {
        file.finish().map(|_| State::Finished { path })
    } else {
        Err((Failure::Interrupted, "No destination".into()))
    }
}

fn no_space() -> FileError {
    (
        Failure::NoSpace,
        "Low space on the destination volume".into(),
    )
}
fn failed((reason, detail): FileError) -> State {
    State::Failed { reason, detail }
}

pub fn file_error(e: &NSError) -> FileError {
    // Foundation often wraps disk errors in a generic write failure.
    // Limit the walk even if the supplied chain is cyclic.
    let mut error = e.retain();
    for _ in 0..8 {
        // SAFETY: this immutable Foundation key is available on all targets.
        let key = unsafe { objc2_foundation::NSUnderlyingErrorKey };
        let Some(next) = error
            .userInfo()
            .objectForKey(key)
            .and_then(|e| e.downcast::<NSError>().ok())
        else {
            break;
        };
        if matches!(
            (next.domain().to_string().as_str(), next.code()),
            ("NSCocoaErrorDomain", 640) | ("NSPOSIXErrorDomain", 28 | 69)
        ) {
            return (Failure::NoSpace, next.localizedDescription().to_string());
        }
        error = next;
    }
    let reason = match (e.domain().to_string().as_str(), e.code()) {
        ("NSCocoaErrorDomain", 640) | ("NSPOSIXErrorDomain", 28 | 69) => Failure::NoSpace,
        ("NSCocoaErrorDomain", 516) | ("NSPOSIXErrorDomain", 17) => Failure::Exists,
        ("NSCocoaErrorDomain", 512..=639 | 642) | ("NSURLErrorDomain", -3003..=-3000) => {
            Failure::NotWritable
        }
        ("NSURLErrorDomain", -999 | -1005) | ("WKErrorDomain", 2) => Failure::Interrupted,
        ("NSURLErrorDomain", _) => Failure::Network,
        _ => Failure::Other,
    };
    (reason, e.localizedDescription().to_string())
}

pub fn answer_download(host: &dyn Host, id: WidgetId, n: u64, answer: WebDownloadAnswer) {
    let Some(delegate) = with_web(host, id, |web| web.delegate.clone()) else {
        return;
    };
    let table = &delegate.ivars().downloads;
    let Some(mut t) = table.borrow_mut().live.remove(&n) else {
        return;
    };
    let Some(decide) = t.pending.take() else {
        table.borrow_mut().live.insert(n, t);
        return;
    };
    let mut state = State::Cancelled;
    if let WebDownloadAnswer::Save { path, overwrite } = answer {
        match host.prepare_download(&path.to_path_buf(), overwrite, t.size) {
            Ok(file) => {
                let url = file.url().retain();
                t.timer = Some(delegate.progress_timer(n, &t.engine));
                t.running = Some((path, file));
                table.borrow_mut().live.insert(n, t);
                decide.call((Retained::as_ptr(&url).cast_mut(),));
                return;
            }
            Err(error) => state = failed(error),
        }
    }
    decide.call((std::ptr::null_mut(),));
    drop(t);
    delegate.changed(n, state);
}

/// Stop even those transfers the core has yet to hear about.
pub fn cancel_all_downloads(host: &dyn Host, id: WidgetId) {
    if let Some(delegate) = with_web(host, id, |web| web.delegate.clone()) {
        delegate.cancel_downloads();
    }
}

pub fn cancel_download(host: &dyn Host, id: WidgetId, n: u64) {
    if let Some(delegate) = with_web(host, id, |web| web.delegate.clone()) {
        let item = delegate.ivars().downloads.borrow_mut().live.remove(&n);
        if let Some(item) = item {
            item.cancel();
            delegate.changed(n, State::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_follows_its_own_policy_until_conversion_or_discard() {
        let mut table = Transfers::default();
        let first = NSObject::new();
        let second = NSObject::new();
        let discarded = table.reserve(&first, false);
        let converted = table.reserve(&second, true);
        assert_eq!(table.slots_used(), 2);
        assert_eq!(table.converted(&second), Some(true));
        assert!(converted.upgrade().is_none());
        assert_eq!(table.converted(&second), None);
        assert_eq!(table.slots_used(), 1);
        // A discarded policy receives no didBecomeDownload callback.
        drop(first);
        assert_eq!(table.slots_used(), 0);
        assert!(discarded.upgrade().is_none());
        let ticket = table.reserve(&second, false);
        assert_eq!(table.slots_used(), 1);
        // A removed iframe can leave the policy object alive.
        let stale = ticket.upgrade().unwrap();
        table.expire(&stale);
        assert_eq!(table.slots_used(), 0);
        assert_eq!(table.converted(&second), None);
        table.reserve(&second, false);
        table.expire(&stale);
        assert_eq!(table.converted(&second), Some(false));
    }

    #[test]
    fn the_last_main_frame_click_can_replace_only_an_unconverted_click() {
        let downloads = std::cell::RefCell::new(Transfers::default());
        let room = || downloads.borrow_mut().slots_used() < 2;
        let response = NSObject::new();
        let first = NSObject::new();
        let last = NSObject::new();
        reserve_slot(&downloads, &response, false, false, room).unwrap();
        let ticket = reserve_slot(&downloads, &first, true, true, room).unwrap();
        // A system that converts all clicks needs a separate slot for each.
        assert!(reserve_slot(&downloads, &last, true, false, room).is_none());
        let stale = ticket.upgrade().unwrap();
        reserve_slot(&downloads, &last, true, true, room).unwrap();
        downloads.borrow_mut().expire(&stale);
        assert_eq!(downloads.borrow_mut().slots_used(), 2);
        assert_eq!(claim_slot(&downloads, &first, true, true, room), None);
        assert_eq!(claim_slot(&downloads, &last, true, true, room), Some(2));
        assert_eq!(downloads.borrow_mut().converted(&response), Some(false));
        // The replacement gets no exemption from its own trust limit.
        reserve_slot(&downloads, &first, true, true, room).unwrap();
        assert!(reserve_slot(&downloads, &last, false, true, || false).is_none());
        assert_eq!(downloads.borrow_mut().slots_used(), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_click_replaces_the_one_before_on_every_macos_before_27() {
        // The system's own word, which no compatibility version changes.
        let version = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .env_remove("SYSTEM_VERSION_COMPAT")
            .output()
            .unwrap();
        let version = String::from_utf8(version.stdout).unwrap();
        let major: u32 = version.split('.').next().unwrap().trim().parse().unwrap();
        assert_eq!(only_the_last_click_starts(), major < 27, "macOS {version}");
    }

    #[test]
    fn a_file_is_missed_once_unless_it_started_and_reports_count_by_reason() {
        let file = |url: &str| File {
            url: url.into(),
            origin: None,
            trusted: false,
        };
        let mut table = Transfers::default();
        let policies = [NSObject::new(), NSObject::new()];
        let allowed: Vec<_> = policies
            .iter()
            .map(|policy| {
                let policy: &AnyObject = policy;
                Rc::new(Allowed {
                    policy: objc2::rc::Weak::new(policy),
                    file: file("a"),
                })
            })
            .collect();
        table.allowed.extend(allowed.iter().cloned());
        table.started(&policies[1]);
        assert!(!table.forget(&allowed[1]), "it started");
        assert!(table.forget(&allowed[0]));
        assert!(!table.forget(&allowed[0]), "once");
        assert!(table.miss(Missed::Dropped, file("a")));
        assert!(table.miss(Missed::Limit, file("b")), "each reason");
        assert!(!table.miss(Missed::Dropped, file("c")));
        let dropped = table.take_missed(Missed::Dropped).unwrap();
        assert_eq!((dropped.count, dropped.url.as_str()), (2, "c"));
        assert_eq!(table.take_missed(Missed::Dropped), None);
        assert_eq!(table.take_missed(Missed::Limit).unwrap().count, 1);
        assert!(table.miss(Missed::Dropped, file("d")), "after a report");
    }

    #[test]
    fn conversion_needs_a_matching_slot_or_fresh_capacity_and_a_running_app() {
        let downloads = std::cell::RefCell::new(Transfers::default());
        let action = NSObject::new();
        let ticket = downloads.borrow_mut().reserve(&action, true);
        assert_eq!(
            claim_slot(&downloads, &action, true, true, || false),
            Some(1)
        );
        assert!(ticket.upgrade().is_none());
        // A late conversion without a reservation has to qualify again.
        assert_eq!(claim_slot(&downloads, &action, true, true, || false), None);
        assert_eq!(
            claim_slot(&downloads, &action, true, true, || downloads
                .borrow_mut()
                .slots_used()
                == 0),
            Some(3)
        );
        downloads.borrow_mut().reserve(&action, true);
        assert_eq!(claim_slot(&downloads, &action, true, false, || false), None);
        downloads.borrow_mut().reserve(&action, false);
        assert_eq!(claim_slot(&downloads, &action, false, false, || true), None);
        assert_eq!(downloads.borrow_mut().slots_used(), 0);
    }

    #[test]
    fn a_completed_download_is_installed_even_when_space_has_run_low() {
        struct CompleteFile;
        impl DownloadTarget for CompleteFile {
            fn url(&self) -> &NSURL {
                unreachable!("WebKit has already written the file")
            }
            fn low_space(&self) -> bool {
                true
            }
            fn finish(&self) -> Result<(), FileError> {
                Ok(())
            }
        }
        let path = NativePath::Utf8("report.txt".into());
        let target = (
            path.clone(),
            Box::new(CompleteFile) as Box<dyn DownloadTarget>,
        );
        assert!(
            matches!(complete(Some(target), Some(3), None), Ok(State::Finished {path: saved}) if saved == path)
        );
    }
}
