//! WebKit requests use the same window queue, sheets and test answers as
//! app dialogs. Their completion blocks must run once, even on teardown.

use super::*;
use crate::appkit::web_view::page_text;
use aluminium_core::protocol::WidgetId;
use objc2::runtime::Bool;
use objc2_app_kit::{NSTextField, NSTextView, NSView};
use objc2_foundation::{NSPoint, NSSize};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::appkit) struct ScriptDialogs {
    count: Cell<u8>,
    quick_cancellations: Cell<u8>,
    muted: Cell<bool>,
}

pub(in crate::appkit) enum WebRequest {
    Files {
        multiple: bool,
        directories: bool,
        reply: RcBlock<dyn Fn(*mut NSArray<NSURL>)>,
    },
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt {
        default: Retained<NSString>,
        reply: RcBlock<dyn Fn(*mut NSString)>,
    },
}

pub(in crate::appkit) struct WebPanel {
    view: WidgetId,
    origin: String,
    message: String,
    dialogs: Rc<ScriptDialogs>,
    request: WebRequest,
    answered: Cell<bool>,
    shown: Cell<Option<Instant>>,
}

/// Display a single-line default without letting formatting spill into
/// the rest of the sheet. Keep the original for an unchanged answer.
fn sheet_text(text: &str, single_line: bool) -> (String, usize) {
    const LIMIT: usize = 2048;
    let mut result = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => (),
            '\r' | '\n' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                result.push(if single_line { '⏎' } else { '\n' });
            }
            c if c.is_control() => result.push(' '),
            c => result.push(c),
        }
    }
    let omitted = if let Some((end, _)) = result.char_indices().nth(LIMIT) {
        let count = result[end..].chars().count();
        result.truncate(end);
        count
    } else {
        0
    };
    (result, omitted)
}

/// NSAlert lays out its entire informative text. Use a fixed-height
/// accessory for longer messages so the buttons stay in reach.
fn scrolling_message(
    mtm: MainThreadMarker,
    message: &str,
    field: Option<&NSTextField>,
) -> Retained<NSView> {
    let accessory = NSView::new(mtm);
    let gap = if field.is_some() { 32.0 } else { 0.0 };
    accessory.setFrameSize(NSSize::new(300.0, 144.0 + gap));
    let scroll = NSTextView::scrollableTextView(mtm);
    scroll.setFrameSize(NSSize::new(300.0, 144.0));
    scroll.setFrameOrigin(NSPoint::new(0.0, gap));
    let text = scroll
        .documentView()
        .unwrap()
        .downcast::<NSTextView>()
        .unwrap();
    text.setEditable(false);
    text.setRichText(false);
    text.setString(&NSString::from_str(message));
    accessory.addSubview(&scroll);
    if let Some(field) = field {
        accessory.addSubview(field);
    }
    accessory
}

impl WebPanel {
    pub(in crate::appkit) fn present(
        shared: &Weak<Shared>,
        view: WidgetId,
        origin: String,
        message: String,
        dialogs: Rc<ScriptDialogs>,
        request: WebRequest,
    ) {
        let panel = Rc::new(Self {
            view,
            origin,
            message,
            dialogs,
            request,
            answered: Cell::new(false),
            shown: Cell::new(None),
        });
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let Some(mut host) = shared.window_of(view) else {
            return;
        };
        let window = loop {
            let key = Retained::as_ptr(&host) as usize;
            if let Some(id) = shared.state.borrow().window_by_ptr.get(&key).copied() {
                break id;
            }
            let Some(parent) = host.parentWindow() else {
                return;
            };
            host = parent;
        };
        if !matches!(panel.request, WebRequest::Files { .. }) {
            if panel.dialogs.muted.get() {
                return;
            }
            let count = &panel.dialogs.count;
            count.set(count.get().saturating_add(1));
        }
        shared.queue_dialog(DialogRequest::Web { window, panel });
        shared.run_dialogs();
    }

    pub(super) fn cancel(&self) {
        self.answer(false, None, None);
    }

    fn answer(&self, accepted: bool, field: Option<&NSTextField>, files: Option<&NSOpenPanel>) {
        if self.answered.replace(true) {
            return;
        }
        match &self.request {
            WebRequest::Alert(reply) => reply.call(()),
            WebRequest::Confirm(reply) => reply.call((Bool::new(accepted),)),
            WebRequest::Prompt { reply, default } => {
                let text = field.filter(|_| accepted).map(|field| {
                    let value = field.stringValue();
                    if !field.isEditable()
                        || page_text(&value) == sheet_text(&page_text(default), true).0
                    {
                        default.clone()
                    } else {
                        value
                    }
                });
                reply.call((text
                    .as_ref()
                    .map_or(std::ptr::null_mut(), |s| Retained::as_ptr(s).cast_mut()),));
            }
            WebRequest::Files { reply, .. } => {
                let urls = files.filter(|_| accepted).map(|panel| panel.URLs());
                reply.call((urls
                    .as_ref()
                    .map_or(std::ptr::null_mut(), |a| Retained::as_ptr(a).cast_mut()),));
            }
        }
    }
}

impl Drop for WebPanel {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Shared {
    pub(super) fn build_web_sheet(
        &self,
        window: WindowId,
        host: Retained<NSWindow>,
        panel: Rc<WebPanel>,
    ) -> Built {
        let mtm = self.state.borrow().mtm;
        if let WebRequest::Files {
            multiple,
            directories,
            ..
        } = &panel.request
        {
            let open = self.open_panel(mtm);
            open.setCanChooseFiles(!directories);
            open.setCanChooseDirectories(*directories);
            open.setAllowsMultipleSelection(*multiple);
            open.setMessage(Some(&NSString::from_str(&panel.origin)));
            let native = Retained::into_super(open.clone());
            let answer = self.prepare_panel(&native, &self.take_file_answer());
            return Built {
                window,
                host,
                dialog: Dialog::Panel(native),
                finish: Box::new(move |response| {
                    panel.answer(response == NSModalResponseOK, None, Some(&open));
                    None
                }),
                answer,
                answerer: None,
                escapes: false,
            };
        }

        let cancellable = !matches!(panel.request, WebRequest::Alert(_));
        let mut buttons = vec![AlertButton::new("OK").role(ButtonRole::Default)];
        if cancellable {
            buttons.push(AlertButton::new("Cancel").role(ButtonRole::Cancel));
        }
        let suppression = (panel.dialogs.count.get() >= 3)
            .then(|| AlertSuppression::new("Prevent this page from showing more dialogs"));
        let (mut message, omitted) = sheet_text(&panel.message, false);
        if omitted > 0 {
            message.push_str(&format!("\n… {omitted} more characters not shown"));
        }
        // Measure with a wrapping label at a conservative width for the
        // sheet's text column. A short string can still wrap many times.
        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(&message), mtm);
        label.setPreferredMaxLayoutWidth(240.0);
        let scroll = omitted > 0 || label.fittingSize().height > 144.0;
        let mut info = if scroll {
            "Scroll to read the message.".to_owned()
        } else {
            message.clone()
        };
        let field = if let WebRequest::Prompt { default, .. } = &panel.request {
            let (preview, hidden) = sheet_text(&page_text(default), true);
            let field = NSTextField::textFieldWithString(&NSString::from_str(&preview), mtm);
            field.setUsesSingleLineMode(true);
            field.setFrameSize(NSSize::new(300.0, 24.0));
            if hidden > 0 {
                field.setEditable(false);
                field.setSelectable(true);
                info.push_str(&format!(
                    "\nDefault is read-only. {hidden} more characters not shown."
                ));
            }
            Some(field)
        } else {
            None
        };
        let (alert, order, answer) = self.build_alert(
            mtm,
            AlertStyle::Informational,
            &panel.origin,
            &info,
            &buttons,
            suppression.as_ref(),
        );
        if scroll {
            alert.setAccessoryView(Some(&scrolling_message(mtm, &message, field.as_deref())));
        } else if let Some(field) = &field {
            alert.setAccessoryView(Some(field));
        }
        if let Some(field) = &field {
            alert.window().setInitialFirstResponder(Some(field));
        }
        // Only script sheets reach here. Time in the queue and time
        // spent laying out the message do not count as time on screen.
        panel.shown.set(Some(Instant::now()));
        let read = alert.clone();
        let answerer = {
            let alert = alert.clone();
            Rc::new(move |answer| native_answer(answer, &alert, &order, cancellable))
        };
        Built {
            window,
            host,
            dialog: Dialog::Alert(alert),
            finish: Box::new(move |response| {
                if suppression_checked(&read) {
                    panel.dialogs.muted.set(true);
                }
                panel.answer(response == NSAlertFirstButtonReturn, field.as_deref(), None);
                None
            }),
            answer,
            answerer: Some(answerer),
            escapes: !cancellable,
        }
    }

    /// A commit, process exit or view removal retires only that view's
    /// requests. Release the state borrow before replying to WebKit.
    pub(in crate::appkit) fn cancel_web_panels(&self, view: WidgetId, page_navigation: bool) {
        let mut retired = Vec::new();
        let active = {
            let mut st = self.state.borrow_mut();
            st.pending_dialogs.retain(|request| {
                if let DialogRequest::Web { panel, .. } = request {
                    if panel.view == view {
                        retired.push(panel.clone());
                        return false;
                    }
                }
                true
            });
            st.sheets_up.values_mut().find_map(|up| {
                let panel = up.web.take_if(|p| p.view == view)?;
                retired.push(panel);
                if let Some(timer) = up.answer.take() {
                    timer.invalidate();
                }
                Some((up.host.clone(), up.sheet.clone()))
            })
        };
        for panel in retired {
            // A page navigation can retire the sheet before the user
            // has had a chance to use the suppression checkbox.
            if page_navigation
                && panel
                    .shown
                    .get()
                    .is_some_and(|shown| shown.elapsed() <= Duration::from_secs(3))
            {
                let count = &panel.dialogs.quick_cancellations;
                count.set(count.get().saturating_add(1));
                if count.get() >= 3 {
                    panel.dialogs.muted.set(true);
                }
            }
            panel.cancel();
        }
        if let Some((host, sheet)) = active {
            if host.attachedSheet().as_deref() == Some(&*sheet) {
                host.endSheet_returnCode(&sheet, NSModalResponseAbort);
            }
        }
    }
}
