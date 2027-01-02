//! Native file dialogs: `ShowFileDialog` through the shell's common item
//! dialogs (`IFileOpenDialog`, `IFileSaveDialog`).
//!
//! A request is queued while its batch applies and a private message is
//! posted to the session's message-only window, so the dialog opens from
//! the message loop once the batch (and the event that produced it) is
//! done: the contract asks for `FileDialogCompleted` after the requesting
//! batch has fully applied, and the core must not be busy while the modal
//! dialog runs its own loop (the app's windows keep working meanwhile, and
//! their events reach the core as usual). Each request gets exactly one
//! `FileDialogCompleted`, `None` when cancelled or when the dialog cannot
//! be shown, unless its window closes first: then no dialog opens (or the
//! open one goes with its owner) and nothing is reported, as the contract
//! asks.
//!
//! The dialog is owned by the requesting window (modal to it), titled with
//! `FileDialogOptions::title`, filtered to `allowed_extensions` (one
//! "Allowed files" filter), and a save dialog starts with
//! `default_filename` and appends the first allowed extension when the user
//! types none. Paths are file-system paths (`FOS_FORCEFILESYSTEM`).
//!
//! An open dialog with `multiple` allows several files
//! (`FOS_ALLOWMULTISELECT`, read back with `GetResults`); with
//! `directories` it picks folders (`FOS_PICKFOLDERS`, no filter). Such a
//! dialog completes with `FileDialogFinished` and every path in the
//! dialog's order; the others keep reporting `FileDialogCompleted`, which
//! the contract treats the same for zero or one path.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{
    DialogPresentation, Event, FileDialogKind, FileDialogOptions, FileDialogResult, WindowId,
};

use super::dispatch::dispatch_event;
use super::state::Shared;
use super::util::{wide, ComGuard};

use windows::core::Interface;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IShellItem, FOS_ALLOWMULTISELECT,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, RegisterWindowMessageW, WM_NULL};

/// A `ShowFileDialog` waiting for the loop.
pub(super) struct PendingDialog {
    id: u64,
    window: WindowId,
    kind: FileDialogKind,
    options: FileDialogOptions,
}

/// The private message that opens queued dialogs.
pub(super) fn dialog_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.FileDialog")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Queue a `ShowFileDialog` and ask the loop to open it.
pub(super) fn request(
    shared: &Shared,
    id: u64,
    window: WindowId,
    kind: FileDialogKind,
    options: FileDialogOptions,
) {
    let modal = options.presentation == DialogPresentation::Modal;
    super::modals::dialog_asked(shared, (!modal).then_some(window));
    super::cues::surface_asked(shared, Some(window));
    shared
        .pending_dialogs
        .borrow_mut()
        .push_back(PendingDialog {
            id,
            window,
            kind,
            options,
        });
    post(shared);
}

fn post(shared: &Shared) {
    let hwnd = shared.state.borrow().timer_hwnd;
    // SAFETY: posts a private message to this session's live message-only
    // window.
    let posted = !hwnd.0.is_null()
        && unsafe { PostMessageW(Some(hwnd), dialog_message(), WPARAM(0), LPARAM(0)) }.is_ok();
    if !posted {
        // No loop will open it: complete as cancelled now (queued if the
        // core is busy).
        let pending: Vec<_> = shared.pending_dialogs.borrow_mut().drain(..).collect();
        for d in pending {
            let cancelled = Event::FileDialogCompleted {
                id: d.id,
                path: None,
            };
            super::dispatch::push(shared, cancelled);
        }
    }
}

/// Open every queued dialog, one after another, and report each result.
/// Runs from the dialog message; if the core is busy (a nested loop inside
/// a batch delivered it), try again later. While a dialog is open, its
/// modal loop delivers the messages for later requests here too: those
/// wait, and the loop below opens them once the open one closes, so
/// dialogs never nest and complete in request order.
pub(super) fn show_pending(shared: &Rc<Shared>) {
    if shared.showing_dialog.get() {
        return;
    }
    if shared.dispatching.get() {
        post(shared);
        return;
    }
    shared.showing_dialog.set(true);
    show_queued(shared);
    shared.showing_dialog.set(false);
}

fn show_queued(shared: &Rc<Shared>) {
    loop {
        let next = shared.pending_dialogs.borrow_mut().pop_front();
        let Some(dialog) = next else { break };
        super::drawn_menu::dismiss(shared);
        if shared.quit.get() {
            break;
        }
        // The requesting window closed while the request waited (a close
        // handler asked for it and let the close go ahead, say): the core
        // has dropped the callback, so open nothing and report nothing,
        // as the contract asks for a dialog whose window closes first.
        let Some(owner) = owner_of(shared, &dialog) else {
            continue;
        };
        // A test driver answers from another thread while the dialog
        // runs its modal loop on this one.
        let response = shared
            .dialog_responses
            .borrow_mut()
            .as_mut()
            .map(|armed| armed.pop_front().flatten());
        let armed_paths = response.clone().flatten().unwrap_or_default();
        if let Some(response) = response {
            let folders = dialog.kind != FileDialogKind::Save && dialog.options.directories;
            answer_dialog(
                Some(owner),
                &dialog.options.title,
                response,
                folders,
                DRIVER_ANSWER_TIMEOUT,
            );
        }
        // App-modal (the default): the app's other windows are disabled
        // while the dialog shows; a sheet is modal to its owner only.
        // A window opened meanwhile is disabled too.
        let modal = dialog.options.presentation == DialogPresentation::Modal;
        super::alerts::end_press(owner);
        if modal {
            super::alerts::begin_app_block(shared, Some(owner), None);
        }
        let paths = show(&dialog, Some(owner), !armed_paths.is_empty()).unwrap_or_default();
        if modal {
            super::alerts::end_app_block(shared);
        }
        // A driver's armed path is reported as given when the dialog
        // accepted that same file, as a test states it (the shell returns
        // long names, where a temporary directory may be spelt in its 8.3
        // form). A different file (a save dialog's default extension
        // added, say) is reported as the dialog returned it.
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|got| {
                armed_paths
                    .iter()
                    .find(|armed| same_file(&got, armed))
                    .cloned()
                    .unwrap_or(got)
            })
            .collect();
        if owner_of(shared, &dialog).is_none() {
            // The window closed while the dialog showed (destroying the
            // owner destroys the dialog): report nothing.
            continue;
        }
        let event = if reports_finished(&dialog) {
            Event::FileDialogFinished(FileDialogResult::new(dialog.id, paths))
        } else {
            Event::FileDialogCompleted {
                id: dialog.id,
                path: paths.into_iter().next(),
            }
        };
        dispatch_event(shared, event);
    }
}

/// Whether `dialog` uses the Phase C options, and so completes with
/// `FileDialogFinished`.
fn reports_finished(dialog: &PendingDialog) -> bool {
    dialog.kind != FileDialogKind::Save && (dialog.options.multiple || dialog.options.directories)
}

/// Whether two spellings of a path name one file, which need not exist:
/// the same name (case aside, as NTFS compares it) in the same directory
/// (resolved, so a short 8.3 spelling matches its long one).
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let dir = |p: &std::path::Path| p.parent().and_then(|d| std::fs::canonicalize(d).ok());
    name(a).is_some() && name(a) == name(b) && dir(a).is_some() && dir(a) == dir(b)
}

/// The requesting window's handle, which owns the dialog.
fn owner_of(shared: &Shared, dialog: &PendingDialog) -> Option<HWND> {
    shared
        .state
        .borrow()
        .windows
        .get(&dialog.window.0)
        .map(|w| w.hwnd)
}

/// Show one dialog modally, owned by `owner`: the chosen paths, none
/// when the user cancels. `armed` (a test driver answers with a path it chose) lets an
/// Open dialog accept a file that doesn't exist: the shell would
/// otherwise answer Open with a "file not found" box and keep its modal
/// loop running, where a test states a path rather than creates it.
fn show(
    dialog: &PendingDialog,
    owner: Option<HWND>,
    armed: bool,
) -> windows::core::Result<Vec<PathBuf>> {
    // Declared first, so dropped after every interface below.
    let _com = ComGuard::init();
    // SAFETY: COM on the one UI thread; every interface is used on this
    // thread only.
    unsafe {
        let clsid = match dialog.kind {
            FileDialogKind::Save => &FileSaveDialog,
            _ => &FileOpenDialog,
        };
        let fd: IFileDialog = CoCreateInstance(clsid, None, CLSCTX_INPROC_SERVER)?;
        let mut options = fd.GetOptions()? | FOS_FORCEFILESYSTEM;
        options |= match dialog.kind {
            FileDialogKind::Save => FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST,
            _ => FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST,
        };
        let opts = &dialog.options;
        let open = dialog.kind != FileDialogKind::Save;
        if armed && open {
            // An Open dialog's defaults include it: clear it, not just
            // leave it out.
            options &= !FOS_FILEMUSTEXIST;
        }
        if open && opts.multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        if open && opts.directories {
            options |= FOS_PICKFOLDERS;
        }
        fd.SetOptions(options)?;
        if !opts.title.is_empty() {
            let title = wide(&opts.title);
            fd.SetTitle(PCWSTR(title.as_ptr()))?;
        }
        let extensions: Vec<String> = opts
            .allowed_extensions
            .iter()
            .map(|e| e.trim_start_matches('.').to_string())
            .filter(|e| !e.is_empty())
            .collect();
        // Kept alive until Show returns: the dialog reads them then.
        let name = wide("Allowed files");
        let spec = wide(
            &extensions
                .iter()
                .map(|e| format!("*.{e}"))
                .collect::<Vec<_>>()
                .join(";"),
        );
        if !extensions.is_empty() && !(open && opts.directories) {
            fd.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            }])?;
        }
        let default_ext = extensions.first().map(|e| wide(e));
        let default_name = opts.default_filename.as_deref().map(wide);
        if dialog.kind == FileDialogKind::Save {
            if let Some(ext) = &default_ext {
                fd.SetDefaultExtension(PCWSTR(ext.as_ptr()))?;
            }
            if let Some(name) = &default_name {
                fd.SetFileName(PCWSTR(name.as_ptr()))?;
            }
        }
        if let Err(e) = fd.Show(owner) {
            // HRESULT_FROM_WIN32(ERROR_CANCELLED)
            if e.code().0 as u32 == 0x8007_04C7 {
                return Ok(Vec::new());
            }
            return Err(e);
        }
        if !open {
            return Ok(path_of(&fd.GetResult()?).into_iter().collect());
        }
        let items = fd.cast::<IFileOpenDialog>()?.GetResults()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount()? {
            paths.extend(path_of(&items.GetItemAt(i)?));
        }
        Ok(paths)
    }
}

/// A shell item's file-system path.
fn path_of(item: &IShellItem) -> Option<PathBuf> {
    // SAFETY: COM on the UI thread; the returned string is freed once
    // copied.
    unsafe {
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = path_from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0 as *const _));
        Some(path)
    }
}

/// The path `wide` names, whatever is in it: a file's name may hold an
/// unpaired surrogate, which is no Unicode text and yet a name to open.
fn path_from_wide(wide: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(wide).into()
}

/// How long a test driver's helper looks for the dialog it answers.
const DRIVER_ANSWER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Answer the next file dialog owned by `owner` (and titled `title`,
/// unless empty) from another thread, as a user would: type the paths
/// into its file name box (one as it is, several quoted and separated by
/// spaces, as the dialog shows a multiple selection) and press
/// Open/Save, or press Cancel for `None`. A folder picker (`folders`)
/// navigates into a folder typed there, so the helper then presses Select
/// Folder again with the box empty, which picks the folder shown.
/// Gives up after `timeout`. Returns whether the dialog was found and
/// answered. For tests: the dialog runs a modal loop on the UI thread, so
/// only another thread can drive it.
pub(super) fn answer_dialog(
    owner: Option<HWND>,
    title: &str,
    paths: Option<Vec<PathBuf>>,
    folders: bool,
    timeout: std::time::Duration,
) -> std::thread::JoinHandle<bool> {
    let title = title.to_string();
    // A handle is not Send; the helper only compares it.
    let owner = owner.map_or(0, |h| h.0 as isize);
    let text = paths.map(|paths| match paths.as_slice() {
        [one] => one.to_string_lossy().into_owned(),
        several => several
            .iter()
            .map(|p| format!("\"{}\"", p.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(" "),
    });
    std::thread::spawn(move || answer(owner, &title, text.as_deref(), folders, timeout))
}

/// The visible file dialog (`#32770`) of this process owned by `owner`
/// (any owner when 0) and titled `title` (any title when empty: an
/// untitled dialog has the system's localized title).
pub(super) fn find_dialog(owner: isize, title: &str) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindow, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
    };
    struct Search<'a> {
        owner: isize,
        title: &'a str,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the &mut Search passed below, alive for the
        // call; the rest are plain queries with buffers valid for their
        // lengths.
        unsafe {
            let search = &mut *(data.0 as *mut Search);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != std::process::id() || !IsWindowVisible(hwnd).as_bool() {
                return true.into();
            }
            let mut buf = [0u16; 256];
            let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
            if String::from_utf16_lossy(&buf[..len]) != "#32770" {
                return true.into();
            }
            if search.owner != 0
                && GetWindow(hwnd, GW_OWNER).unwrap_or_default().0 as isize != search.owner
            {
                return true.into();
            }
            if !search.title.is_empty() {
                // Sized to the title: a fixed buffer would cut a long one
                // short, and it would never match.
                let mut title = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
                let len = GetWindowTextW(hwnd, &mut title).max(0) as usize;
                if String::from_utf16_lossy(&title[..len]) != search.title {
                    return true.into();
                }
            }
            search.found = Some(hwnd);
        }
        false.into()
    }
    let mut search = Search {
        owner,
        title,
        found: None,
    };
    // SAFETY: the callback only reads window state; `search` outlives the
    // call.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

fn answer(
    owner: isize,
    title: &str,
    path: Option<&str>,
    folders: bool,
    timeout: std::time::Duration,
) -> bool {
    use windows::Win32::UI::Controls::EM_SETSEL;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetClassNameW, IsWindowVisible, SendMessageW, IDCANCEL, IDOK, WM_CHAR,
        WM_COMMAND,
    };
    let deadline = std::time::Instant::now() + timeout;
    let dialog = loop {
        if let Some(hwnd) = find_dialog(owner, title) {
            break hwnd;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let Some(path) = path else {
        // SAFETY: a command to a live window; processed by its own thread.
        unsafe {
            let _ = PostMessageW(
                Some(dialog),
                WM_COMMAND,
                WPARAM(IDCANCEL.0 as usize),
                LPARAM(0),
            );
        }
        return true;
    };
    // The file name box: the visible Edit in a ComboBox (inside a
    // ComboBoxEx32 in an open dialog, a DirectUI sink in a save dialog)
    // that is not the address bar's (hidden until clicked, but skipped
    // explicitly in case it is showing).
    struct Search {
        edit: Option<HWND>,
        /// A folder picker's box is a plain Edit, not one in a ComboBox.
        any_parent: bool,
    }
    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 64];
        // SAFETY: the buffer is valid for its length.
        let len = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..len])
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        use windows::Win32::UI::WindowsAndMessaging::GetParent;
        // SAFETY: data is the &mut Search passed below, alive for the call.
        let search = unsafe { &mut *(data.0 as *mut Search) };
        // SAFETY: plain queries on windows of the dialog.
        if class_of(hwnd) != "Edit" || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return true.into();
        }
        let mut parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
        if class_of(parent) != "ComboBox" && !search.any_parent {
            return true.into();
        }
        for _ in 0..6 {
            parent = unsafe { GetParent(parent) }.unwrap_or_default();
            if parent.0.is_null() {
                break;
            }
            if matches!(
                class_of(parent).as_str(),
                "Address Band Root" | "ReBarWindow32"
            ) {
                return true.into();
            }
        }
        search.edit = Some(hwnd);
        false.into()
    }
    let mut search = Search {
        edit: None,
        any_parent: folders,
    };
    // Wait for the dialog to finish populating.
    while search.edit.is_none() {
        // SAFETY: the callback only reads window state; `search` outlives
        // the call.
        unsafe {
            let _ = EnumChildWindows(
                Some(dialog),
                Some(visit),
                LPARAM(&mut search as *mut Search as isize),
            );
        }
        if search.edit.is_some() || std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let Some(edit) = search.edit else {
        // Never leave the dialog blocking the UI thread's modal loop: the
        // caller sees a cancel (and this helper's failure).
        // SAFETY: a command to a live window; processed by its own thread.
        unsafe {
            let _ = PostMessageW(
                Some(dialog),
                WM_COMMAND,
                WPARAM(IDCANCEL.0 as usize),
                LPARAM(0),
            );
        }
        return false;
    };
    // Type the path as the keyboard would: select what the box holds,
    // then one WM_CHAR per UTF-16 unit, so the dialog sees every edit (a
    // save dialog keeps its own copy of the name and ignores WM_SETTEXT).
    // The UI thread handles posted messages in order, so OK comes last.
    // SAFETY: cross-thread messages to the dialog's live windows.
    unsafe {
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        for unit in path.encode_utf16() {
            let _ = PostMessageW(Some(edit), WM_CHAR, WPARAM(usize::from(unit)), LPARAM(1));
        }
        let _ = PostMessageW(Some(dialog), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
    }
    if folders {
        use windows::Win32::UI::WindowsAndMessaging::IsWindow;
        // Let the picker navigate, then pick the folder it shows.
        let settle = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < settle {
            std::thread::sleep(std::time::Duration::from_millis(250));
            // SAFETY: plain query; cross-thread messages to the dialog's
            // live windows, handled in order by its thread.
            unsafe {
                if !IsWindow(Some(dialog)).as_bool() {
                    return true;
                }
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                let _ = PostMessageW(Some(edit), WM_CHAR, WPARAM(0x08), LPARAM(1));
                let _ = PostMessageW(Some(dialog), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
            }
        }
    }
    closes_or_cancel(dialog, deadline)
}

/// Wait for `dialog` to close after an answer. If it is still open at
/// `deadline` (the dialog refused the path and showed a message box, say),
/// dismiss the message box and cancel the dialog, so the UI thread's modal
/// loop always ends; returns whether the answer closed it.
fn closes_or_cancel(dialog: HWND, deadline: std::time::Instant) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, IDCANCEL, IDNO, IDOK, WM_COMMAND};
    let deadline = deadline.max(std::time::Instant::now() + std::time::Duration::from_secs(5));
    // SAFETY (loop and below): plain queries and posted commands to the
    // dialog's windows, processed by their own thread.
    while std::time::Instant::now() < deadline {
        if !unsafe { IsWindow(Some(dialog)) }.as_bool() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // Dismiss whatever the dialog shows on top first (an error box runs
    // its own modal loop, and the dialog ignores commands under it), then
    // cancel the dialog. A box may lack Cancel (an OK-only task dialog
    // ignores it), so its other dismissing buttons are tried in turn.
    let dismiss = [IDCANCEL, IDNO, IDOK];
    for round in 0..15 {
        unsafe {
            if !IsWindow(Some(dialog)).as_bool() {
                break;
            }
            let (target, command) = match owned_popup(dialog) {
                Some(popup) => (popup, dismiss[round % dismiss.len()]),
                None => (dialog, IDCANCEL),
            };
            let _ = PostMessageW(
                Some(target),
                WM_COMMAND,
                WPARAM(command.0 as usize),
                LPARAM(0),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    false
}

/// A visible window that `dialog` owns (an error or confirmation box),
/// found among its thread's windows. `GetLastActivePopup` would miss a
/// box that never became active, as on a machine where the test process
/// doesn't hold the foreground.
fn owned_popup(dialog: HWND) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
    };
    struct Search {
        owner: HWND,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the &mut Search passed below, alive for the
        // call; the rest are plain queries.
        unsafe {
            let search = &mut *(data.0 as *mut Search);
            if IsWindowVisible(hwnd).as_bool()
                && GetWindow(hwnd, GW_OWNER).unwrap_or_default() == search.owner
            {
                search.found = Some(hwnd);
                return false.into();
            }
        }
        true.into()
    }
    let mut search = Search {
        owner: dialog,
        found: None,
    };
    // SAFETY: plain queries; `search` outlives the call.
    unsafe {
        let thread = GetWindowThreadProcessId(dialog, None);
        let _ = EnumThreadWindows(
            thread,
            Some(visit),
            LPARAM(&mut search as *mut Search as isize),
        );
    }
    search.found
}

#[cfg(test)]
mod tests {
    use super::path_from_wide;
    use std::os::windows::ffi::OsStrExt;

    /// A file whose name has an unpaired surrogate used to be dropped from
    /// what the user chose.
    #[test]
    fn a_path_keeps_an_unpaired_surrogate() {
        let name = |middle: u16| {
            let mut wide: Vec<u16> = "C:\\notes\\a".encode_utf16().collect();
            wide.push(middle);
            wide.extend(".txt".encode_utf16());
            wide
        };
        for middle in [0xD800, 0xDC00, u16::from(b'b')] {
            let wide = name(middle);
            let path = path_from_wide(&wide);
            assert_eq!(path.as_os_str().encode_wide().collect::<Vec<_>>(), wide);
        }
    }
}
