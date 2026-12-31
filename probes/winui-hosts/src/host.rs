//! WinUI in a window and a message loop of our own: no
//! `Microsoft.UI.Xaml.Window`, and no `Application.Start`, which would own
//! the loop.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::rc::Rc;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::MSG;
use windows_core::{implement_decl, Array, EventRevoker, Interface, Ref, HSTRING};

type Result<T> = windows_core::Result<T>;
use crate::bindings::*;
use crate::handler;

implement_decl! {
    #[compose]
    impl Provider as pub Provider_Impl: [IApplicationOverrides, IXamlMetadataProvider]
}

/// The XAML application object. It runs nothing: XAML asks it for the types
/// and the styles of the controls.
#[derive(Default)]
pub struct Provider {
    controls: OnceLock<XamlControlsXamlMetaDataProvider>,
}

impl Provider {
    pub fn application() -> Result<Application> {
        Application::compose(Self::default())
    }

    fn controls(&self) -> Result<XamlControlsXamlMetaDataProvider> {
        if let Some(controls) = self.controls.get() {
            return Ok(controls.clone());
        }
        let controls = XamlControlsXamlMetaDataProvider::new()?;
        Ok(self.controls.get_or_init(|| controls).clone())
    }
}

impl IApplicationOverrides_Impl for Provider_Impl {
    fn OnLaunched(&self, _: Ref<LaunchActivatedEventArgs>) -> Result<()> {
        Ok(())
    }
}

impl IXamlMetadataProvider_Impl for Provider_Impl {
    fn GetXamlType(&self, r#type: &TypeName) -> Result<IXamlType> {
        self.controls()?.GetXamlType(r#type)
    }

    fn GetXamlTypeByFullName(&self, name: &HSTRING) -> Result<IXamlType> {
        self.controls()?
            .GetXamlTypeByFullName(&name.to_string_lossy())
    }

    fn GetXmlnsDefinitions(&self) -> Result<Array<XmlnsDefinition>> {
        self.controls()?.GetXmlnsDefinitions()
    }
}

thread_local! {
    // Never dropped by the thread: its locals end under the loader's lock,
    // where nothing of WinRT may run. `Runtime::end` ends them.
    /// The thread's dispatcher queue, when it is ours. A thread has one for
    /// its whole life: also after a failed start, and between sessions.
    static QUEUE: ManuallyDrop<RefCell<Option<DispatcherQueueController>>> =
        const { ManuallyDrop::new(RefCell::new(None)) };
    /// XAML keeps its application object until the queue ends, also after a
    /// failed start. Making a second one meanwhile ends in an abort: the
    /// factory gives back more references than it took.
    static APPLICATION: ManuallyDrop<RefCell<Option<Application>>> =
        const { ManuallyDrop::new(RefCell::new(None)) };
    static RUNTIME: ManuallyDrop<RefCell<Option<Rc<Runtime>>>> =
        const { ManuallyDrop::new(RefCell::new(None)) };
}

/// Whether the thread has a dispatcher queue, anyone's.
pub fn has_queue() -> bool {
    DispatcherQueue::GetForCurrentThread().is_ok()
}

fn ensure_queue() -> Result<()> {
    if !has_queue() {
        let queue = DispatcherQueueController::CreateOnCurrentThread()?;
        QUEUE.with(|q| q.replace(Some(queue)));
    }
    Ok(())
}

/// WinUI on this thread.
pub struct Runtime {
    // In the order they end.
    manager: WindowsXamlManager,
    _requested: Option<EventRevoker>,
    application: Application,
}

impl Runtime {
    /// The thread's runtime, started if this is the first call. It stays,
    /// for the next session, until [`end`](Self::end).
    pub fn of_thread(resources: Option<&Path>) -> Result<Rc<Self>> {
        if let Some(runtime) = RUNTIME.with(|r| r.borrow().clone()) {
            return Ok(runtime);
        }
        let runtime = Rc::new(Self::start(resources)?);
        RUNTIME.with(|r| r.replace(Some(runtime.clone())));
        Ok(runtime)
    }

    pub fn started() -> bool {
        RUNTIME.with(|r| r.borrow().is_some())
    }

    /// End WinUI on this thread, and its queue when it is ours: the last
    /// thing the thread does with either.
    pub fn end() -> Result<()> {
        drop(RUNTIME.with(|r| r.take()));
        drop(APPLICATION.with(|a| a.take()));
        match QUEUE.with(|q| q.take()) {
            // Runs what is still queued, then ends the queue.
            Some(queue) => queue.cast::<IDispatcherQueueController2>()?.ShutdownQueue(),
            None => Ok(()),
        }
    }

    /// The thread must be a single-threaded apartment.
    ///
    /// `resources` is the file with XAML's styles and texts, for a program
    /// that is not in the runtime's folder; otherwise `resources.pri` beside
    /// the program is found.
    pub fn start(resources: Option<&Path>) -> Result<Self> {
        ensure_queue()?;
        let known = APPLICATION.with(|a| a.borrow().clone());
        let application = match known {
            Some(application) => application,
            None => {
                let application = Provider::application()?;
                APPLICATION.with(|a| a.replace(Some(application.clone())));
                application
            }
        };
        let requested = match resources {
            Some(file) => {
                let name = HSTRING::from(file.as_os_str());
                Some(
                    application
                        .cast::<IApplication2>()?
                        .ResourceManagerRequested(handler!(
                            move |args: ResourceManagerRequestedEventArgs| {
                                let made = ResourceManager::CreateInstance(&name.to_string_lossy())
                                    .and_then(|m| {
                                        args.SetCustomResourceManager(
                                            &m.cast::<IResourceManager>()?,
                                        )
                                    });
                                if let Err(error) = made {
                                    eprintln!(
                                        "aluminium-winui: {}: {error}",
                                        name.to_string_lossy()
                                    );
                                }
                            }
                        ))?,
                )
            }
            None => None,
        };
        let manager = WindowsXamlManager::InitializeForCurrentThread()?;
        // Closes the manager when the styles cannot be loaded.
        let runtime = Self {
            manager,
            _requested: requested,
            application,
        };
        let styles: ResourceDictionary = XamlControlsResources::new()?.cast()?;
        runtime
            .application
            .Resources()?
            .MergedDictionaries()?
            .Append(&styles)?;
        Ok(runtime)
    }

    pub fn application(&self) -> &Application {
        &self.application
    }

    pub fn queue(&self) -> Result<DispatcherQueue> {
        DispatcherQueue::GetForCurrentThread()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if let Ok(manager) = self.manager.cast::<IClosable>() {
            let _ = manager.Close();
        }
    }
}

/// XAML content in a child window of `parent`.
pub struct Island {
    source: DesktopWindowXamlSource,
}

impl Island {
    pub fn new(parent: HWND) -> Result<Self> {
        let source = DesktopWindowXamlSource::new()?;
        source.Initialize(WindowId {
            value: parent.0 as u64,
        })?;
        Ok(Self { source })
    }

    pub fn source(&self) -> &DesktopWindowXamlSource {
        &self.source
    }

    pub fn bridge(&self) -> Result<DesktopChildSiteBridge> {
        self.source.SiteBridge()
    }

    pub fn set_content(&self, content: &UIElement) -> Result<()> {
        self.source.SetContent(content)
    }

    /// Put the island at `rect` in its parent's client area, in pixels.
    pub fn place(&self, rect: RECT) -> Result<()> {
        let bridge = self.bridge()?.cast::<IDesktopSiteBridge>()?;
        bridge.MoveAndResize(RectInt32 {
            x: rect.left,
            y: rect.top,
            width: (rect.right - rect.left).max(0),
            height: (rect.bottom - rect.top).max(0),
        })
    }
}

impl Drop for Island {
    fn drop(&mut self) {
        if let Ok(source) = self.source.cast::<IClosable>() {
            let _ = source.Close();
        }
    }
}

/// Move the focus into an island. `false` when nothing in it takes it.
pub fn navigate(
    source: &DesktopWindowXamlSource,
    reason: XamlSourceFocusNavigationReason,
) -> Result<bool> {
    let request =
        XamlSourceFocusNavigationRequest::CreateInstanceWithHintRect(reason, Rect::default())?;
    source.NavigateFocus(&request)?.WasFocusMoved()
}

type PreTranslate = unsafe extern "system" fn(*const c_void) -> i32;

/// Offer a message of our loop to WinUI's input before it is translated:
/// keyboard accelerators and focus in an island need it. `true` when WinUI
/// took it.
pub fn pre_translate(message: &MSG) -> bool {
    static FUNCTION: OnceLock<Option<PreTranslate>> = OnceLock::new();
    let function = FUNCTION.get_or_init(|| {
        // SAFETY: the file is the runtime's, which stays loaded; the
        // function's signature is the SDK's (Microsoft.UI.Dispatching.Interop.h).
        unsafe {
            let module = LoadLibraryW(windows::core::w!("Microsoft.UI.Windowing.Core.dll")).ok()?;
            let function = GetProcAddress(module, windows::core::s!("ContentPreTranslateMessage"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                PreTranslate,
            >(function))
        }
    });
    // SAFETY: `message` is a whole message from this thread's queue.
    function.is_some_and(|f| unsafe { f((message as *const MSG).cast()) } != 0)
}
