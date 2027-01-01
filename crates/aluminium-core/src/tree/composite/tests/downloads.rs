use super::*;
use crate::headless::DownloadStart;
use crate::protocol::{
    DownloadAnswer, DownloadsMissed, DownloadsMissedReason, FileDialogKind, FileDialogOptions,
    WebDownloadAnswer, WebDownloadState,
};
use crate::runtime::downloads::LOGGED;
use crate::tree::NativePath;
use std::path::Path;

fn listen(events: EventMask) -> Op {
    Op::Listen {
        id: NodeId(1),
        events,
    }
}
fn page(events: EventMask) -> HeadlessUi {
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    ui.core()
        .apply_ops(&[
            create(1, "WebView"),
            prop(1, "url", text("https://example.com")),
            listen(events),
            open(1),
        ])
        .unwrap();
    ui.apply_mutations(ui.core().init());
    ui.core().take_app_events();
    ui
}
fn start(ui: &mut HeadlessUi) -> u64 {
    ui.start_download(
        ui.only(WidgetKind::WebView),
        DownloadStart::new("data:text/plain,contents")
            .name("../CON")
            .mime("text/plain")
            .size(1 << 53),
    )
}
fn apply(ui: &mut HeadlessUi, ops: &[Op]) {
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
}
fn answer(download: u64, answer: DownloadAnswer) -> Op {
    Op::AnswerDownload {
        id: NodeId(1),
        download,
        answer,
    }
}
fn save(n: u64) -> Op {
    answer(
        n,
        DownloadAnswer::Save {
            path: NativePath::from_path(Path::new("file")),
            overwrite: false,
        },
    )
}
#[test]
fn all_observes_without_taking_over_and_panels_share_the_apps_queue() {
    let mut ui = page(EventMask::ALL);
    let panel = |id, title| Op::ShowFileDialog {
        id,
        window: WindowId(1),
        kind: FileDialogKind::Open,
        options: FileDialogOptions::new(title),
    };
    apply(&mut ui, &[panel(101, "before")]);
    let n = start(&mut ui);
    apply(&mut ui, &whole("WebView", 1, false, vec![]));
    assert_eq!(ui.file_dialogs.len(), 1);
    let (&before, p) = ui.file_dialogs.iter().next().unwrap();
    assert_eq!(p.options.title, "before");
    ui.complete_file_dialog(before, None);
    assert_eq!(ui.file_dialogs.len(), 1);
    let (&dialog, p) = ui.file_dialogs.iter().next().unwrap();
    assert_eq!(p.kind, FileDialogKind::Save);
    assert_eq!(p.options.title, "Save a file from a web page");
    assert_eq!(p.options.default_filename.as_deref(), Some("-CON.txt"));
    assert_eq!(p.options.message.as_deref(), Some("From a web page"));
    ui.existing_paths.insert("out".into());
    ui.complete_file_dialog(dialog, Some("out".into()));
    assert!(matches!(
        ui.download_answer(n),
        Some(WebDownloadAnswer::Save {
            overwrite: true,
            ..
        })
    ));
}
#[test]
fn an_app_panel_reaches_the_host_while_a_download_panel_is_open() {
    let mut ui = page(EventMask::ALL);
    start(&mut ui);
    let download = *ui.file_dialogs.keys().next().unwrap();
    apply(
        &mut ui,
        &[Op::ShowFileDialog {
            id: 102,
            window: WindowId(1),
            kind: FileDialogKind::Open,
            options: FileDialogOptions::new("after"),
        }],
    );
    assert_eq!(ui.file_dialogs.len(), 2);
    assert_eq!(ui.file_dialogs[&download].kind, FileDialogKind::Save);
    ui.complete_file_dialog(download, None);
    assert_eq!(ui.file_dialogs.len(), 1);
    let (&after, panel) = ui.file_dialogs.iter().next().unwrap();
    assert_eq!(panel.options.title, "after");
    ui.complete_file_dialog(after, None);
    assert!(ui.file_dialogs.is_empty());
}

#[test]
fn a_download_waits_for_both_app_dialogs_even_when_the_second_finishes_first() {
    let mut ui = page(EventMask::ALL);
    let panel = |id, kind| Op::ShowFileDialog {
        id,
        window: WindowId(1),
        kind,
        options: FileDialogOptions::default(),
    };
    apply(
        &mut ui,
        &[
            panel(101, FileDialogKind::Open),
            panel(102, FileDialogKind::Save),
        ],
    );
    start(&mut ui);
    let mut ids: Vec<_> = ui.file_dialogs.keys().copied().collect();
    ids.sort_unstable();
    assert_eq!(ids.len(), 2);
    ui.complete_file_dialog(ids[1], None);
    assert_eq!(ui.file_dialogs.len(), 1);
    assert!(ui.file_dialogs.contains_key(&ids[0]));
    ui.complete_file_dialog(ids[0], None);
    assert_eq!(ui.file_dialogs.len(), 1);
    let panel = ui.file_dialogs.values().next().unwrap();
    assert_eq!(panel.options.default_filename.as_deref(), Some("-CON.txt"));
}

#[test]
fn a_waiting_download_also_waits_for_an_app_panel_requested_after_it() {
    let mut ui = page(EventMask::ALL);
    let panel = |id, title| Op::ShowFileDialog {
        id,
        window: WindowId(1),
        kind: FileDialogKind::Open,
        options: FileDialogOptions::new(title),
    };
    apply(&mut ui, &[panel(101, "A")]);
    let a = *ui.file_dialogs.keys().next().unwrap();
    start(&mut ui);
    assert_eq!(ui.file_dialogs.len(), 1);
    apply(&mut ui, &[panel(102, "B")]);
    assert_eq!(ui.file_dialogs.len(), 2);

    ui.complete_file_dialog(a, None);
    assert_eq!(ui.file_dialogs.len(), 1);
    let (&b, dialog) = ui.file_dialogs.iter().next().unwrap();
    assert_eq!(dialog.options.title, "B");
    ui.complete_file_dialog(b, None);
    assert_eq!(ui.file_dialogs.len(), 1);
    let download = ui.file_dialogs.values().next().unwrap();
    assert_eq!(download.kind, FileDialogKind::Save);
    assert_eq!(
        download.options.default_filename.as_deref(),
        Some("-CON.txt")
    );
}

#[test]
fn questions_are_numbered_and_changes_follow_them_across_subjects() {
    let mut ui = page(EventMask::DOWNLOADS);
    let n = start(&mut ui);
    assert!(matches!(
        &ui.core().take_app_events()[..],
        [AppEvent::Node { kind: NodeEventKind::DownloadRequested(req), .. }]
            if req.download == 1 && req.size.is_none()
                && req.url == "data:text/plain" && req.name == "-CON.txt"
    ));
    apply(
        &mut ui,
        &[
            save(1),
            answer(1, DownloadAnswer::Refuse),
            whole("WebView", 4, false, vec![]).remove(0),
        ],
    );
    ui.download_progress(n, u64::MAX, Some(1 << 53));
    ui.advance_timers(99);
    ui.download_progress(n, 3, None);
    ui.advance_timers(1);
    ui.download_progress(n, 4, None);
    ui.finish_download(n);
    ui.finish_download(n);
    let events = ui.core().take_app_events();
    let changes: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                kind: NodeEventKind::DownloadChanged { download: 1, state },
                ..
            } => Some(state),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            changes.as_slice(),
            [
                WebDownloadState::Running {
                    received: 9007199254740991,
                    total: None
                },
                WebDownloadState::Running { received: 4, .. },
                WebDownloadState::Finished { .. }
            ]
        ),
        "{events:?}"
    );
    apply(&mut ui, &[save(1)]);
}
#[test]
fn unlistening_refuses_questions_but_leaves_accepted_files_alone() {
    let mut ui = page(EventMask::DOWNLOADS);
    let (a, b, c) = (start(&mut ui), start(&mut ui), start(&mut ui));
    apply(
        &mut ui,
        &[
            save(1),
            answer(
                2,
                DownloadAnswer::Ask {
                    name: Some("other".into()),
                },
            ),
            listen(EventMask::ALL),
        ],
    );
    ui.core().take_app_events();
    assert_eq!(ui.download_answer(c), Some(&WebDownloadAnswer::Refuse));
    let (&id, p) = ui.file_dialogs.iter().next().unwrap();
    assert_eq!(p.options.default_filename.as_deref(), Some("other.txt"));
    ui.complete_file_dialog(id, Some("other".into()));
    ui.finish_download(a);
    ui.finish_download(b);
    assert_eq!(ui.existing_paths.len(), 2);
    assert!(ui.core().take_app_events().is_empty());
}
#[test]
fn ending_a_client_clears_its_questions_panels_and_transfers() {
    let mut ui = page(EventMask::DOWNLOADS);
    let (a, b, c) = (start(&mut ui), start(&mut ui), start(&mut ui));
    apply(
        &mut ui,
        &[save(1), answer(2, DownloadAnswer::Ask { name: None })],
    );
    let old = *ui.file_dialogs.keys().next().unwrap();
    apply(&mut ui, &[Op::EndDownloads, save(3)]);
    assert!(ui.file_dialogs.is_empty());
    assert!(!ui.core().file_dialog_pending(old));
    assert_eq!(ui.download_answer(b), Some(&WebDownloadAnswer::Refuse));
    assert_eq!(ui.download_answer(c), Some(&WebDownloadAnswer::Refuse));
    ui.finish_download(a);
    assert!(ui.existing_paths.is_empty());
}
#[test]
fn limits_and_translated_confirmation_use_the_headless_clock() {
    let mut ui = page(EventMask::ALL);
    apply(
        &mut ui,
        &[
            prop(1, "downloadPanels", Value::Int(1)),
            prop(1, "downloadWithinMs", Value::Int(200)),
            prop(1, "downloadPageMore", text("More?")),
            prop(1, "downloadLive", Value::Int(2)),
        ],
    );
    start(&mut ui);
    start(&mut ui);
    assert!(
        ui.alerts.is_empty(),
        "the first sheet still owns the window"
    );
    let n = start(&mut ui);
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    let dismiss = |ui: &mut HeadlessUi| {
        let id = *ui.file_dialogs.keys().next().unwrap();
        ui.complete_file_dialog(id, None);
    };
    dismiss(&mut ui);
    let id = ui.front_alert(WindowId(1)).unwrap();
    assert_eq!(ui.alerts[&id].title, "More?");
    ui.complete_alert(id, Some(1));
    dismiss(&mut ui);
    ui.advance_timers(199);
    start(&mut ui);
    dismiss(&mut ui);
    ui.advance_timers(1);
    let n = start(&mut ui);
    let id = ui.front_alert(WindowId(1)).unwrap();
    ui.complete_alert(id, Some(0));
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    ui.advance_timers(999);
    let n = start(&mut ui);
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    apply(&mut ui, &[prop(1, "reload", Value::Bool(true))]);
    start(&mut ui);
    dismiss(&mut ui);
}

#[test]
fn quitting_refuses_held_questions_and_cancels_transfers_before_quit() {
    let mut ui = page(EventMask::DOWNLOADS);
    let running = start(&mut ui);
    let held = start(&mut ui);
    apply(&mut ui, &[save(1)]);
    ui.core().handle().run_on_ui(crate::runtime::quit).unwrap();
    let batch = ui.core().wake();
    assert!(matches!(batch.last(), Some(Mutation::Quit)), "{batch:?}");
    let cancelled: Vec<_> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::CancelWebDownload { download, .. } => Some(*download),
            _ => None,
        })
        .collect();
    let refused: Vec<_> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::AnswerWebDownload {
                download,
                answer: WebDownloadAnswer::Refuse,
                ..
            } => Some(*download),
            _ => None,
        })
        .collect();
    assert_eq!(cancelled, [running]);
    assert_eq!(refused, [held]);
}

#[test]
fn another_node_cannot_cancel_a_transfer_and_a_late_answer_cannot_restart_one() {
    let mut ui = page(EventMask::DOWNLOADS);
    let n = start(&mut ui);
    ui.core().take_app_events();
    ui.download_progress(n, 2, None);
    assert!(
        ui.core().take_app_events().is_empty(),
        "no progress while deciding"
    );
    apply(
        &mut ui,
        &[
            save(1),
            Op::CancelDownload {
                id: NodeId(2),
                download: 1,
            },
        ],
    );
    ui.finish_download(n);
    assert!(ui.existing_paths.contains(Path::new("file")));
    let held = start(&mut ui);
    apply(
        &mut ui,
        &[
            listen(EventMask::NONE),
            save(2),
            listen(EventMask::DOWNLOADS),
        ],
    );
    assert_eq!(ui.download_answer(held), Some(&WebDownloadAnswer::Refuse));
    assert!(ui.file_dialogs.is_empty());
}

#[test]
fn the_limit_compares_the_apps_total_to_the_asking_views_setting() {
    let mut ui = client(&[
        create(10, "VStack"),
        create(1, "WebView"),
        create(2, "WebView"),
        prop(2, "downloadLiveInApp", Value::Int(1)),
        slot(10, "children", 1),
        slot(10, "children", 2),
        open(10),
    ]);
    let mut ids: Vec<_> = ui
        .widgets
        .iter()
        .filter_map(|(&id, w)| (w.kind == WidgetKind::WebView).then_some(id))
        .collect();
    ids.sort();
    assert_eq!(ids.len(), 2);
    let first = ui.start_download(ids[0], DownloadStart::new("first"));
    let second = ui.start_download(ids[1], DownloadStart::new("second"));
    assert!(ui.download_answer(first).is_none());
    assert_eq!(ui.download_answer(second), Some(&WebDownloadAnswer::Refuse));
    let third = ui.start_download(ids[0], DownloadStart::new("third"));
    assert!(ui.download_answer(third).is_none());
}

#[test]
fn panels_are_counted_when_shown_and_a_confirmation_goes_with_its_view() {
    let mut ui = client(&[
        create(10, "VStack"),
        create(1, "WebView"),
        prop(1, "downloadPanels", Value::Int(2)),
        slot(10, "children", 1),
        open(10),
    ]);
    for _ in 0..4 {
        start(&mut ui);
    }
    assert!(ui.alerts.is_empty());
    ui.advance_timers(61_000);
    // The first has expired. The next two actually appear now. The
    // fourth must ask immediately after those two, before its own panel.
    for _ in 0..3 {
        assert!(ui.alerts.is_empty());
        assert_eq!(ui.file_dialogs.len(), 1);
        let id = *ui.file_dialogs.keys().next().unwrap();
        ui.complete_file_dialog(id, None);
    }
    let alert = ui.front_alert(WindowId(1)).unwrap();
    assert!(ui.file_dialogs.is_empty());
    apply(&mut ui, &[Op::RemoveNode { id: NodeId(1) }]);
    assert!(!ui.core().window_alert_pending(alert));
    assert!(ui.alerts.is_empty() && ui.file_dialogs.is_empty());
}

#[test]
fn an_explicit_reload_ends_a_grant_even_inside_its_interval() {
    let mut ui = page(EventMask::ALL);
    apply(&mut ui, &[prop(1, "downloadPanels", Value::Int(0))]);
    start(&mut ui);
    let id = ui.front_alert(WindowId(1)).unwrap();
    ui.complete_alert(id, Some(1));
    let file = *ui.file_dialogs.keys().next().unwrap();
    ui.complete_file_dialog(file, None);
    apply(&mut ui, &[prop(1, "reload", Value::Bool(true))]);
    start(&mut ui);
    assert!(ui.front_alert(WindowId(1)).is_some());
}

#[test]
fn panel_permission_is_exactly_the_name_present_at_acceptance() {
    let mut ui = page(EventMask::ALL);
    let save = |ui: &mut HeadlessUi| {
        let n = start(ui);
        let dialog = *ui.file_dialogs.keys().next().unwrap();
        ui.complete_file_dialog(dialog, Some("doc".into()));
        n
    };
    let first = save(&mut ui);
    let second = save(&mut ui);
    for n in [first, second] {
        assert!(matches!(
            ui.download_answer(n),
            Some(WebDownloadAnswer::Save {
                overwrite: false,
                ..
            })
        ));
    }
    ui.finish_download(first);
    ui.finish_download(second);
    let third = save(&mut ui);
    assert!(matches!(
        ui.download_answer(third),
        Some(WebDownloadAnswer::Save {
            overwrite: true,
            ..
        })
    ));
}

#[test]
fn burst_permissions_are_local_and_rotating_sources_still_prompt() {
    let mut ui = page(EventMask::ALL);
    apply(&mut ui, &[prop(1, "downloadPanels", Value::Int(1))]);
    let ask = |ui: &mut HeadlessUi, site: &str, trusted| {
        ui.start_download(
            ui.only(WidgetKind::WebView),
            DownloadStart::new(site).origin(site).trusted(trusted),
        )
    };
    let dismiss = |ui: &mut HeadlessUi| {
        let dialog = *ui.file_dialogs.keys().next().unwrap();
        ui.complete_file_dialog(dialog, None);
    };
    let (a, b, c) = ("https://a.test", "https://b.test", "https://c.test");
    ask(&mut ui, a, false);
    dismiss(&mut ui);
    ask(&mut ui, a, false);
    let alert = ui.front_alert(WindowId(1)).unwrap();
    ui.complete_alert(alert, Some(0));
    let n = ask(&mut ui, a, false);
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    ask(&mut ui, b, true);
    dismiss(&mut ui);
    let n = ask(&mut ui, c, false);
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
    ask(&mut ui, b, true);
    assert!(ui.front_alert(WindowId(1)).is_some());
    ui.complete_alert(ui.front_alert(WindowId(1)).unwrap(), Some(0));
    apply(&mut ui, &[prop(1, "reload", Value::Bool(true))]);
    for site in [a, b] {
        ask(&mut ui, site, false);
        dismiss(&mut ui);
    }
    ask(&mut ui, c, false);
    let alert = ui.front_alert(WindowId(1)).unwrap();
    ui.complete_alert(alert, Some(1));
    dismiss(&mut ui);
    ask(&mut ui, c, false);
    dismiss(&mut ui);
    ask(&mut ui, b, false);
    assert!(ui.front_alert(WindowId(1)).is_some());
}

#[test]
fn refusing_rotating_sources_stops_every_question_but_leaves_app_exports_alone() {
    let mut ui = page(EventMask::ALL);
    let id = ui.only(WidgetKind::WebView);
    for i in 0..200 {
        let n = ui.start_download(
            id,
            DownloadStart::new("file").origin(format!("https://ad.test:{}", 8000 + i)),
        );
        if i < 6 {
            let panel = *ui.file_dialogs.keys().next().unwrap();
            ui.complete_file_dialog(panel, None);
        } else {
            if i == 6 {
                let alert = ui.front_alert(WindowId(1)).unwrap();
                ui.complete_alert(alert, Some(0));
            }
            assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
        }
        assert!(ui.alerts.is_empty() && ui.file_dialogs.is_empty());
    }
    for _ in 0..3 {
        ui.start_download(
            id,
            DownloadStart::new("export")
                .origin("https://app.test")
                .trusted(true),
        );
        assert!(ui.alerts.is_empty());
        let panel = *ui.file_dialogs.keys().next().unwrap();
        ui.complete_file_dialog(panel, None);
    }
    ui.start_download(
        id,
        DownloadStart::new("export")
            .origin("https://app.test")
            .trusted(true),
    );
    assert!(ui.front_alert(WindowId(1)).is_some());
}

#[test]
fn live_slots_are_reserved_even_before_a_binding_answers() {
    let mut ui = page(EventMask::DOWNLOADS);
    let id = ui.only(WidgetKind::WebView);
    for i in 0..9 {
        let n = ui.start_download(id, DownloadStart::new("file").trusted(i >= 7));
        if i == 6 {
            assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
        } else {
            assert!(ui.download_answer(n).is_none());
        }
    }
    let n = ui.start_download(id, DownloadStart::new("export").trusted(true));
    assert_eq!(ui.download_answer(n), Some(&WebDownloadAnswer::Refuse));
}

#[test]
fn mime_is_limited_before_the_request_reaches_a_binding() {
    let mut ui = page(EventMask::DOWNLOADS);
    ui.start_download(
        ui.only(WidgetKind::WebView),
        DownloadStart::new("file").mime("ä".repeat(500)),
    );
    assert!(matches!(
        &ui.core().take_app_events()[..],
        [AppEvent::Node { kind: NodeEventKind::DownloadRequested(req), .. }]
            if req.mime == "ä".repeat(255)
    ));
}

fn missed(count: u32) -> DownloadsMissed {
    DownloadsMissed {
        reason: DownloadsMissedReason::Dropped,
        count,
        url: "https://example.com/a?token=secret".into(),
        origin: Some("https://example.com".into()),
        trusted: true,
    }
}

#[test]
fn a_client_hears_of_missed_downloads_or_stderr_does() {
    LOGGED.take();
    let mut ui = page(EventMask::DOWNLOADS_MISSED);
    let id = ui.only(WidgetKind::WebView);
    ui.miss_downloads(id, missed(49));
    assert!(matches!(
        &ui.core().take_app_events()[..],
        [AppEvent::Node { id: NodeId(1), kind: NodeEventKind::DownloadsMissed(m), .. }]
            if **m == missed(49)
    ));
    // Of a data URL, which holds the file itself, only the header.
    let data = DownloadsMissed {
        url: "data:text/plain,contents".into(),
        ..missed(1)
    };
    ui.miss_downloads(id, data);
    assert!(matches!(
        &ui.core().take_app_events()[..],
        [AppEvent::Node { kind: NodeEventKind::DownloadsMissed(m), .. }]
            if m.url == "data:text/plain"
    ));
    assert_eq!(LOGGED.take(), [""; 0]);
    // Listening to something else of the page is no listening to this.
    apply(
        &mut ui,
        &[listen(EventMask::CONTENT | EventMask::DOWNLOADS)],
    );
    ui.miss_downloads(id, missed(49));
    let limit = DownloadsMissed {
        reason: DownloadsMissedReason::Limit,
        origin: None,
        ..missed(1)
    };
    ui.miss_downloads(id, limit);
    assert!(ui.core().take_app_events().is_empty());
    let lines = LOGGED.take();
    assert_eq!(lines.len(), 2, "each report, not one for each run");
    assert_eq!(
        lines[0],
        "Aluminium: 49 web downloads from https://example.com never started by the web engine, \
         which may start only the last of several at once"
    );
    assert_eq!(
        lines[1],
        "Aluminium: 1 web download from an unknown origin refused, more at once than the web \
         view's limit"
    );
}

/// `ALL` was 65535 before the bit was new, and a client may have it as a number.
#[test]
fn a_client_with_the_all_of_an_older_version_is_sent_no_missed_downloads() {
    LOGGED.take();
    let mut ui = page(EventMask(0xffff));
    ui.miss_downloads(ui.only(WidgetKind::WebView), missed(49));
    assert!(ui.core().take_app_events().is_empty());
    assert_eq!(LOGGED.take().len(), 1);
}

#[test]
fn a_request_that_the_core_refuses_for_the_limit_is_missed_too() {
    LOGGED.take();
    let mut ui = page(EventMask::DOWNLOADS | EventMask::DOWNLOADS_MISSED);
    apply(&mut ui, &[prop(1, "downloadLive", Value::Int(1))]);
    let first = start(&mut ui);
    let second = start(&mut ui);
    assert_eq!(ui.download_answer(first), None);
    assert_eq!(ui.download_answer(second), Some(&WebDownloadAnswer::Refuse));
    let events = ui.core().take_app_events();
    let missed: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                kind: NodeEventKind::DownloadsMissed(m),
                ..
            } => Some((m.reason, m.count, m.url.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        missed,
        [(DownloadsMissedReason::Limit, 1, "data:text/plain")]
    );
    assert_eq!(LOGGED.take(), [""; 0]);
}

#[test]
fn a_rust_app_hears_of_missed_downloads_in_a_batch() {
    LOGGED.take();
    let heard = crate::signal(Vec::new());
    let mut ui = HeadlessUi::new(crate::app::App::new().window(crate::app::Window::new(
        "Page",
        move || {
            crate::view::WebView::new("https://example.com")
                .on_downloads_missed(move |m| heard.update(|all| all.push(m)))
                .into()
        },
    )));
    let id = ui.only(WidgetKind::WebView);
    ui.miss_downloads(id, missed(3));
    assert_eq!(heard.get_untracked(), [missed(3)]);
    assert_eq!(LOGGED.take(), [""; 0]);
}
