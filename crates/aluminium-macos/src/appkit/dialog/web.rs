//! WebKit requests use the same window queue, sheets and test answers as
//! app dialogs. Their completion blocks must run once, even on teardown.

use super::*;
use aluminium_apple_web::{CommitOrigin, PageOrigin, ScriptDialog};
use aluminium_core::protocol::WidgetId;
use objc2_app_kit::{
    NSFont, NSFontAttributeName, NSStringDrawing, NSTextField, NSTextView, NSView,
};
use objc2_foundation::{NSDictionary, NSPoint, NSSize};

/// A page's file input, waiting for its files.
pub(in crate::appkit) struct FileRequest {
    origin: PageOrigin,
    multiple: bool,
    directories: bool,
    reply: RcBlock<dyn Fn(*mut NSArray<NSURL>)>,
    answered: Cell<bool>,
}

impl FileRequest {
    pub(in crate::appkit) fn new(
        origin: PageOrigin,
        multiple: bool,
        directories: bool,
        reply: RcBlock<dyn Fn(*mut NSArray<NSURL>)>,
    ) -> Self {
        Self {
            origin,
            multiple,
            directories,
            reply,
            answered: Cell::new(false),
        }
    }

    /// The files chosen, or `None` for a cancelled panel. Only the first
    /// answer counts.
    fn answer(&self, urls: Option<&NSArray<NSURL>>) {
        if !self.answered.replace(true) {
            let urls = urls.map_or(std::ptr::null_mut(), |urls| {
                std::ptr::from_ref(urls).cast_mut()
            });
            self.reply.call((urls,));
        }
    }
}

impl Drop for FileRequest {
    fn drop(&mut self) {
        self.answer(None);
    }
}

/// What a page asks for. Each answers WebKit when dropped, if it has not
/// before.
pub(in crate::appkit) enum WebRequest {
    Files(FileRequest),
    Script(ScriptDialog),
}

pub(in crate::appkit) struct WebPanel {
    view: WidgetId,
    request: WebRequest,
}

impl WebPanel {
    pub(super) fn cancel(&self) {
        match &self.request {
            WebRequest::Files(files) => files.answer(None),
            WebRequest::Script(dialog) => dialog.cancel(),
        }
    }
}

/// The space for a line of an alert's title.
const TITLE_WIDTH: f64 = 210.0;
/// And for an open panel's message, in a narrow panel.
const PANEL_WIDTH: f64 = 360.0;
/// The most lines either takes to say who asks.
const LINES: usize = 6;

/// `origin` on lines of at most `width` points in `font`.
fn who_asks(origin: &PageOrigin, font: &NSFont, width: f64) -> String {
    // SAFETY: a constant of AppKit's; its value in the attributes is a font.
    let attributes =
        unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[font as &AnyObject]) };
    origin.lines(LINES, |line| {
        // SAFETY: the attributes are of the type their names ask for.
        let size = unsafe { NSString::from_str(line).sizeWithAttributes(Some(&attributes)) };
        size.width <= width
    })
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

impl Shared {
    /// Queue what a page of `view` asks for as a sheet of the view's window.
    /// Without a window, or with the page's dialogs stopped, the request is
    /// dropped, which cancels it.
    pub(in crate::appkit) fn present_web_panel(
        self: &Rc<Self>,
        view: WidgetId,
        request: WebRequest,
    ) {
        let Some(mut host) = self.window_of(view) else {
            return;
        };
        let window = loop {
            let key = Retained::as_ptr(&host) as usize;
            if let Some(id) = self.state.borrow().window_by_ptr.get(&key).copied() {
                break id;
            }
            let Some(parent) = host.parentWindow() else {
                return;
            };
            host = parent;
        };
        if matches!(&request, WebRequest::Script(dialog) if !dialog.admit()) {
            return;
        }
        let panel = Rc::new(WebPanel { view, request });
        self.queue_dialog(DialogRequest::Web { window, panel });
        self.run_dialogs();
    }

    pub(super) fn build_web_sheet(
        &self,
        window: WindowId,
        host: Retained<NSWindow>,
        panel: Rc<WebPanel>,
    ) -> Built {
        let mtm = self.state.borrow().mtm;
        let dialog = match &panel.request {
            WebRequest::Files(files) => {
                let open = self.open_panel(mtm);
                open.setCanChooseFiles(!files.directories);
                open.setCanChooseDirectories(files.directories);
                open.setAllowsMultipleSelection(files.multiple);
                let font = NSFont::messageFontOfSize(0.0);
                let origin = who_asks(&files.origin, &font, PANEL_WIDTH);
                open.setMessage(Some(&NSString::from_str(&origin)));
                let native = Retained::into_super(open.clone());
                let answer = self.prepare_panel(&native, &self.take_file_answer());
                return Built {
                    window,
                    host,
                    dialog: Dialog::Panel(native),
                    finish: Box::new(move |response| {
                        if let WebRequest::Files(files) = &panel.request {
                            let chosen = (response == NSModalResponseOK).then(|| open.URLs());
                            files.answer(chosen.as_deref());
                        }
                        None
                    }),
                    answer,
                    answerer: None,
                    escapes: false,
                };
            }
            WebRequest::Script(dialog) => dialog,
        };

        let cancellable = dialog.cancellable();
        let mut buttons = vec![AlertButton::new("OK").role(ButtonRole::Default)];
        if cancellable {
            buttons.push(AlertButton::new("Cancel").role(ButtonRole::Cancel));
        }
        let suppression = dialog.mute_offer().map(AlertSuppression::new);
        let (message, shortened) = dialog.message();
        // Measure with a wrapping label at a conservative width for the
        // sheet's text column. A short string can still wrap many times.
        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(&message), mtm);
        label.setPreferredMaxLayoutWidth(240.0);
        let scroll = shortened || label.fittingSize().height > 144.0;
        let mut info = if scroll {
            "Scroll to read the message.".to_owned()
        } else {
            message.clone()
        };
        let field = dialog.default_text().map(|(text, read_only)| {
            let field = NSTextField::textFieldWithString(&NSString::from_str(&text), mtm);
            field.setUsesSingleLineMode(true);
            field.setFrameSize(NSSize::new(300.0, 24.0));
            if let Some(note) = read_only {
                field.setEditable(false);
                field.setSelectable(true);
                info.push('\n');
                info.push_str(&note);
            }
            field
        });
        let title_font = NSFont::boldSystemFontOfSize(NSFont::systemFontSize());
        let (alert, order, answer) = self.build_alert(
            mtm,
            AlertStyle::Informational,
            &who_asks(dialog.origin(), &title_font, TITLE_WIDTH),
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
        // Time in the queue and time spent laying out the message do not
        // count as time on screen.
        dialog.set_shown();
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
                if let WebRequest::Script(dialog) = &panel.request {
                    if suppression_checked(&read) {
                        dialog.mute();
                    }
                    let text = field.as_ref().map(|field| field.stringValue());
                    dialog.answer(response == NSAlertFirstButtonReturn, text.as_deref());
                }
                None
            }),
            answer,
            answerer: Some(answerer),
            escapes: !cancellable,
        }
    }

    /// A commit (by `page`), or an app load, process exit or view removal
    /// (`None`), retires
    /// only that view's requests. Release the state borrow before replying to WebKit.
    pub(in crate::appkit) fn cancel_web_panels(&self, view: WidgetId, page: Option<CommitOrigin>) {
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
            match (&panel.request, page) {
                (WebRequest::Script(dialog), Some(origin)) => dialog.page_left(origin),
                _ => panel.cancel(),
            }
        }
        if let Some((host, sheet)) = active {
            if host.attachedSheet().as_deref() == Some(&*sheet) {
                host.endSheet_returnCode(&sheet, NSModalResponseAbort);
            }
        }
    }
}
