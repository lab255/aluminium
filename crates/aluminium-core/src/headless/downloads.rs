//! The fake network process. A test supplies bytes received and the end.
use super::HeadlessUi;
use crate::protocol::*;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct DownloadStart {
    url: String,
    name: String,
    mime: String,
    size: Option<u64>,
    origin: Option<String>,
    trusted: bool,
    user_initiated: Option<bool>,
}
impl DownloadStart {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
    pub fn mime(mut self, mime: impl Into<String>) -> Self {
        self.mime = mime.into();
        self
    }
    pub fn size(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }
    pub fn origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }
    pub fn trusted(mut self, value: bool) -> Self {
        self.trusted = value;
        self
    }
    pub fn user_initiated(mut self, value: bool) -> Self {
        self.user_initiated = Some(value);
        self
    }
}
#[derive(Default)]
pub(super) struct Downloads {
    pub(super) next: u64,
    owners: HashMap<u64, WidgetId>,
    answers: HashMap<u64, WebDownloadAnswer>,
    done: HashSet<u64>,
    pending: Vec<WebDownloadChange>,
    pub(super) navigation: HashSet<u64>,
}
impl HeadlessUi {
    pub fn start_download(&mut self, id: WidgetId, start: DownloadStart) -> u64 {
        assert_eq!(self.widgets[&id].kind, WidgetKind::WebView);
        self.downloads.next += 1;
        let download = self.downloads.next;
        self.downloads.owners.insert(download, id);
        let DownloadStart {
            url,
            name,
            mime,
            size,
            origin,
            trusted,
            user_initiated,
        } = start;
        self.event(Event::WebDownloadRequested(Box::new(WebDownloadRequest {
            id,
            download,
            url,
            name,
            mime,
            size,
            origin,
            trusted,
            user_initiated,
        })));
        download
    }
    /// The page in `id` asked for downloads that will not come.
    pub fn miss_downloads(&mut self, id: WidgetId, missed: DownloadsMissed) {
        assert_eq!(self.widgets[&id].kind, WidgetKind::WebView);
        self.event(Event::WebDownloadsMissed {
            id,
            missed: Box::new(missed),
        });
    }
    pub fn download_answer(&self, download: u64) -> Option<&WebDownloadAnswer> {
        self.downloads.answers.get(&download)
    }
    pub fn download_progress(&mut self, n: u64, received: u64, total: Option<u64>) {
        self.download_change(n, WebDownloadState::Running { received, total })
    }
    pub fn fail_download(&mut self, n: u64, reason: WebDownloadFailure) {
        self.download_change(
            n,
            WebDownloadState::Failed {
                reason,
                detail: String::new(),
            },
        )
    }
    pub fn finish_download(&mut self, n: u64) {
        let Some(WebDownloadAnswer::Save { path, overwrite }) = self.download_answer(n).cloned()
        else {
            return;
        };
        if self.downloads.done.contains(&n) || !self.downloads.owners.contains_key(&n) {
            return;
        }
        if !self.existing_paths.insert(path.to_path_buf()) && !overwrite {
            self.fail_download(n, WebDownloadFailure::Exists)
        } else {
            self.download_change(n, WebDownloadState::Finished { path })
        }
    }
    fn download_change(&mut self, n: u64, state: WebDownloadState) {
        if self.downloads.done.contains(&n) {
            return;
        }
        let Some(&id) = self.downloads.owners.get(&n) else {
            return;
        };
        if !matches!(state, WebDownloadState::Running { .. }) {
            self.downloads.done.insert(n);
        }
        self.event(Event::WebDownloadChanged(WebDownloadChange {
            id,
            download: n,
            state,
        }));
    }
    pub(super) fn download_mutation(
        &mut self,
        id: WidgetId,
        n: u64,
        answer: Option<WebDownloadAnswer>,
    ) {
        assert!(
            self.widgets.contains_key(&id),
            "download for unknown widget"
        );
        assert_eq!(self.downloads.owners.get(&n), Some(&id));
        let state = if let Some(a) = answer {
            assert!(
                self.downloads.answers.insert(n, a.clone()).is_none(),
                "download answered twice"
            );
            match a {
                WebDownloadAnswer::Refuse => WebDownloadState::Cancelled,
                WebDownloadAnswer::Save {
                    path,
                    overwrite: false,
                } if self.existing_paths.contains(&path.to_path_buf()) => {
                    WebDownloadState::Failed {
                        reason: WebDownloadFailure::Exists,
                        detail: String::new(),
                    }
                }
                _ => return,
            }
        } else {
            WebDownloadState::Cancelled
        };
        if self.downloads.done.insert(n) {
            self.downloads.pending.push(WebDownloadChange {
                id,
                download: n,
                state,
            });
        }
    }
    pub(super) fn settle_downloads(&mut self) {
        self.downloads
            .owners
            .retain(|_, id| self.widgets.contains_key(id));
        self.alerts
            .retain(|id, p| p.window.is_none() || self.core.window_alert_pending(*id));
        self.alerts_shown.retain(|id| self.alerts.contains_key(id));
        self.file_dialogs
            .retain(|id, _| self.core.file_dialog_pending(*id));
        for end in std::mem::take(&mut self.downloads.pending) {
            if self.widgets.contains_key(&end.id) {
                self.event(Event::WebDownloadChanged(end));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::headless_capabilities;
    use crate::prelude::*;
    use std::{cell::RefCell, rc::Rc};

    fn page(f: impl Fn(DownloadRequest) + 'static) -> HeadlessUi {
        let f = Rc::new(f);
        HeadlessUi::new(App::new().window(Window::new("Files", move || {
            let f = f.clone();
            WebView::new("https://example.org")
                .on_download(move |q| f(q))
                .into()
        })))
    }

    #[test]
    fn client_reload_spares_a_rust_apps_held_request_and_running_download() {
        let held = Rc::new(RefCell::new(None));
        let h = held.clone();
        let mut ui = page(move |q| *h.borrow_mut() = Some(q));
        let id = ui.only(WidgetKind::WebView);
        let running = ui.start_download(id, DownloadStart::new("first"));
        held.take().unwrap().save_to("first");
        ui.flush();
        let waiting = ui.start_download(id, DownloadStart::new("second"));
        ui.core()
            .apply_ops(&[crate::tree::Op::EndDownloads])
            .unwrap();
        ui.flush();
        assert!(ui.download_answer(waiting).is_none());
        held.take().unwrap().save_to("second");
        ui.flush();
        ui.finish_download(running);
        ui.finish_download(waiting);
        assert_eq!(ui.existing_paths.len(), 2);
    }

    #[test]
    fn removing_a_view_releases_a_listener_that_keeps_its_download() {
        for close_window in [true, false] {
            let held = Rc::new(RefCell::new(None));
            let h = held.clone();
            let mut ui = page(move |q| *h.borrow_mut() = Some(q));
            let id = ui.only(WidgetKind::WebView);
            ui.start_download(id, DownloadStart::new("file"));
            let d = held.take().unwrap().save_to("file");
            let marker = Rc::new(());
            let weak = Rc::downgrade(&marker);
            d.clone().on_change(move |_| {
                let _ = (&marker, &d);
            });
            ui.flush();
            assert!(weak.upgrade().is_some());
            if close_window {
                ui.request_close(ui.window_of(id));
            } else {
                assert!(ui.core().handle().run_on_ui(quit).is_ok());
                ui.flush();
            }
            assert!(weak.upgrade().is_none());
            drop(ui);
        }
    }

    #[test]
    fn an_interruption_while_the_app_is_deciding_is_delivered_once() {
        let held = Rc::new(RefCell::new(None));
        let h = held.clone();
        let mut ui = page(move |q| *h.borrow_mut() = Some(q));
        let id = ui.only(WidgetKind::WebView);
        let n = ui.start_download(id, DownloadStart::new("report"));
        ui.fail_download(n, WebDownloadFailure::Interrupted);
        let states = Rc::new(RefCell::new(Vec::new()));
        let listener = states.clone();
        let d = held
            .take()
            .unwrap()
            .save_to("report")
            .on_change(move |s| listener.borrow_mut().push(s));
        d.on_change(|_| panic!("the same end was delivered again"));
        ui.flush();
        assert!(ui.download_answer(n).is_none());
        assert!(matches!(
            states.take().as_slice(),
            [WebDownloadState::Failed {
                reason: WebDownloadFailure::Interrupted,
                ..
            }]
        ));
    }

    #[test]
    fn an_answer_can_wait_across_navigation_and_cancellation_ends_it_once() {
        let held = Rc::new(RefCell::new(None));
        let h = held.clone();
        let mut ui = page(move |q| *h.borrow_mut() = Some(q));
        let id = ui.only(WidgetKind::WebView);
        let n = ui.start_download(
            id,
            DownloadStart::new("a".repeat(2100))
                .name("report.exe")
                .mime("application/pdf"),
        );
        ui.advance_timers(120000);
        assert!(ui.navigate(
            id,
            "https://example.org/b",
            NavigationKind::LinkActivated,
            false
        ));
        assert!(ui.download_answer(n).is_none());
        let request = held.take().unwrap();
        assert_eq!(request.url().len(), 2048);
        assert_eq!(request.name(), "report.exe.pdf");
        let states = Rc::new(RefCell::new(Vec::new()));
        let seen = states.clone();
        let d = request
            .save_to("report")
            .on_change(move |s| seen.borrow_mut().push(s));
        ui.flush();
        d.cancel();
        ui.flush();
        ui.finish_download(n);
        assert_eq!(states.take(), [WebDownloadState::Cancelled]);
        assert!(ui.existing_paths.is_empty());
        let n = ui.start_download(id, DownloadStart::new("later"));
        drop(held.take());
        ui.flush();
        assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    }

    #[test]
    fn never_overwrite_an_existing_or_racing_file_without_permission() {
        let states = Rc::new(RefCell::new(Vec::new()));
        let seen = states.clone();
        let mut ui = page(move |q| {
            let seen = seen.clone();
            let d = if q.trusted() {
                q.save_over("doc")
            } else {
                q.save_to("doc")
            };
            d.on_change(move |s| seen.borrow_mut().push(s));
        });
        let id = ui.only(WidgetKind::WebView);
        let n = ui.start_download(id, DownloadStart::new("first"));
        ui.existing_paths.insert("doc".into());
        ui.finish_download(n);
        ui.start_download(id, DownloadStart::new("second"));
        let n = ui.start_download(id, DownloadStart::new("third").trusted(true));
        ui.finish_download(n);
        use WebDownloadState::*;
        assert!(matches!(
            states.take().as_slice(),
            [
                Failed {
                    reason: WebDownloadFailure::Exists,
                    ..
                },
                Failed {
                    reason: WebDownloadFailure::Exists,
                    ..
                },
                Finished { .. }
            ]
        ));
    }

    #[test]
    fn navigation_downloads_and_destinations_require_separate_capabilities() {
        for (nav, export) in [(false, false), (true, true), (true, false)] {
            let caps = Capabilities {
                web_navigation_downloads: nav,
                web_download_export: export,
                file_dialogs: false,
                ..headless_capabilities()
            };
            let mut ui = HeadlessUi::with_capabilities(
                App::new().window(Window::new("Report", || {
                    WebView::new("https://example.org")
                        .on_navigation(|_| NavigationAnswer::Download)
                        .into()
                })),
                caps,
            );
            let id = ui.only(WidgetKind::WebView);
            assert!(!ui.navigate(
                id,
                "https://example.org/b",
                NavigationKind::LinkActivated,
                false
            ));
            assert_eq!(
                ui.download_answer(1),
                match (nav, export) {
                    (false, _) => None,
                    (true, true) => Some(&WebDownloadAnswer::Export),
                    _ => Some(&WebDownloadAnswer::Refuse),
                }
            );
        }
    }

    #[test]
    fn an_unknown_source_is_identified_and_a_trusted_one_needs_no_warning() {
        for (origin,expected) in [
            ("https://bücher.com:80/a","From xn--bcher-kva.com"),
            ("https://127.0.0.1","From 127.0.0.1"),
            ("https://[::1]:3000","From [::1]"),
            ("file:///test","From a local file"),
            ("null","From a web page"),
            ("https://really-long-leading-label-that-makes-the-whole-name-too-long.example.co.uk","From ….example.co.uk"),
        ]{
            let mut ui=page(|q|{q.ask();});
            let id=ui.only(WidgetKind::WebView);
            let n=ui.start_download(id,DownloadStart::new("test").origin(origin));
            let (&k,p)=ui.file_dialogs.iter().next().unwrap();
            assert_eq!(p.options.message.as_deref(),Some(expected));
            ui.complete_file_dialog(k,None);
            assert_eq!(ui.download_answer(n),Some(&WebDownloadAnswer::Refuse));
            ui.start_download(id,DownloadStart::new("test").trusted(true));
            assert!(ui.file_dialogs.values().next().unwrap().options.message.is_none());
            ui.request_close(ui.window_of(id));
            assert!(ui.file_dialogs.is_empty());
        }
    }
}
