use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Win32::Foundation::{HMODULE, MAX_PATH};
use windows::Win32::Globalization::{SetProcessPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleFileNameExW};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_A,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, SetForegroundWindow,
};
use windows_core::{implement_decl, Array, Interface, Ref};

use crate::bindings::*;

type Outcome<T> = Result<T, Box<dyn Error>>;

implement_decl! {
    #[compose]
    impl Provider as pub Provider_Impl: [IApplicationOverrides, IXamlMetadataProvider]
}

/// The application object XAML asks for the types of its controls.
#[derive(Default)]
pub struct Provider {
    controls: OnceLock<XamlControlsXamlMetaDataProvider>,
}

impl Provider {
    fn controls(&self) -> windows_core::Result<&XamlControlsXamlMetaDataProvider> {
        if self.controls.get().is_none() {
            let _ = self.controls.set(XamlControlsXamlMetaDataProvider::new()?);
        }
        Ok(self.controls.get().expect("just set"))
    }
}

impl IApplicationOverrides_Impl for Provider_Impl {
    fn OnLaunched(&self, _: Ref<LaunchActivatedEventArgs>) -> windows_core::Result<()> {
        Ok(())
    }
}

impl IXamlMetadataProvider_Impl for Provider_Impl {
    fn GetXamlType(&self, r#type: &TypeName) -> windows_core::Result<IXamlType> {
        self.controls()?.GetXamlType(r#type)
    }

    fn GetXamlTypeByFullName(
        &self,
        name: &windows_core::HSTRING,
    ) -> windows_core::Result<IXamlType> {
        self.controls()?
            .GetXamlTypeByFullName(&name.to_string_lossy())
    }

    fn GetXmlnsDefinitions(&self) -> windows_core::Result<Array<XmlnsDefinition>> {
        self.controls()?.GetXmlnsDefinitions()
    }
}

thread_local! {
    static APPLICATION: RefCell<Option<Application>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Option<(Window, UIElement, TextBox)>> = const { RefCell::new(None) };
    static TYPED: Cell<bool> = const { Cell::new(false) };
    /// How it went, once it is over.
    static OUTCOME: RefCell<Option<Outcome<()>>> = const { RefCell::new(None) };
}

const TITLE: &str = "Aluminium WinUI launch";

/// Until the window has shown, typed and closed itself. With arguments, a
/// language and texts: WinUI runs in that language, and its controls have to
/// show those texts of its own.
pub fn run() -> Outcome<()> {
    // SAFETY: the start of the thread that has the window.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    if let Some(language) = std::env::args().nth(1) {
        // For `resources.pri`, and for the `.mui` files: those follow the
        // language that Windows shows itself in.
        ApplicationLanguages::SetPrimaryLanguageOverride(&language)?;
        let list = HSTRING::from(format!("{language}\0"));
        // SAFETY: a list that ends in two zeros, the string's own the second.
        unsafe { SetProcessPreferredUILanguages(MUI_LANGUAGE_NAME, &list, None)? };
    }
    Application::Start(&ApplicationInitializationCallback::new(|_| {
        let started = Application::compose(Provider::default()).and_then(|application| {
            APPLICATION.set(Some(application));
            let queue = DispatcherQueue::GetForCurrentThread()?;
            // From another thread, so that what is between two steps is
            // WinUI's own time.
            std::thread::spawn(move || {
                for _ in 0..600 {
                    std::thread::sleep(Duration::from_millis(50));
                    let _ = queue.TryEnqueue(&DispatcherQueueHandler::new(step));
                }
                eprintln!("aluminium-winui-launch: nothing after 30 seconds");
                std::process::exit(1);
            });
            Ok(())
        });
        if let Err(error) = started {
            // Nothing would end the loop.
            eprintln!("aluminium-winui-launch: {error}");
            std::process::exit(1);
        }
    }))?;
    let outcome = OUTCOME.take();
    outcome.unwrap_or_else(|| Err("the loop ended before the window closed".into()))
}

fn step() {
    if OUTCOME.with_borrow(Option::is_some) {
        return;
    }
    let outcome = match next() {
        Ok(false) => return,
        Ok(true) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = &outcome {
        eprintln!("aluminium-winui-launch: {error}");
        std::process::exit(1);
    }
    OUTCOME.set(Some(outcome));
    // The last window's end is the loop's.
    if let Some((window, ..)) = SHOWN.take() {
        let _ = window.Close();
    }
}

/// The next step; `true` when all is done.
fn next() -> Outcome<bool> {
    let Some((_, content, field)) = SHOWN.with_borrow(Clone::clone) else {
        SHOWN.set(Some(open()?));
        return Ok(false);
    };
    if !TYPED.get() {
        // The key goes to the window in front, so ours has to be.
        // SAFETY: plain queries and a request.
        let in_front = unsafe {
            let own = FindWindowW(None, &HSTRING::from(TITLE))?;
            let _ = SetForegroundWindow(own);
            GetForegroundWindow() == own
        };
        if in_front && field.cast::<UIElement>()?.Focus(FocusState::Programmatic)? {
            println!("the window is shown and its text field has the focus");
            press_a()?;
            TYPED.set(true);
        }
        return Ok(false);
    }
    let text = field.Text()?;
    if text.is_empty() {
        return Ok(false);
    }
    if text != "a" {
        return Err(format!("typed \"a\", and the field has {text:?}").into());
    }
    println!("the character that was typed is in the field");
    texts(&content)?;
    modules()?;
    Ok(true)
}

fn open() -> Outcome<(Window, UIElement, TextBox)> {
    let styles: ResourceDictionary = XamlControlsResources::new()?.cast()?;
    let application = Application::Current()?;
    application
        .Resources()?
        .MergedDictionaries()?
        .Append(&styles)?;
    // The last two have texts of WinUI's own: from `resources.pri`, and from
    // the file of the language.
    let content = XamlReader::Load(
        "<StackPanel xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' \
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'><TextBox x:Name='field'/>\
         <NumberBox SpinButtonPlacementMode='Inline'/><ToggleSwitch/></StackPanel>",
    )?;
    let field = content.cast::<FrameworkElement>()?.FindName("field")?;
    let content: UIElement = content.cast()?;
    let window = Window::new()?;
    window.SetTitle(TITLE)?;
    window.SetContent(&content)?;
    window.Activate()?;
    Ok((window, content, field.cast()?))
}

/// The texts of the program's arguments are among those of the controls: what
/// they show, and what they are called for a screen reader.
fn texts(content: &UIElement) -> Outcome<()> {
    let mut shown = Vec::new();
    let mut left = vec![content.cast::<DependencyObject>()?];
    while let Some(element) = left.pop() {
        if let Ok(block) = element.cast::<TextBlock>() {
            shown.push(block.Text()?);
        }
        shown.push(AutomationProperties::GetName(&element)?);
        for at in 0..VisualTreeHelper::GetChildrenCount(&element)? {
            left.push(VisualTreeHelper::GetChild(&element, at)?);
        }
    }
    shown.retain(|text| !text.is_empty());
    println!("texts: {}", shown.join(", "));
    for text in std::env::args().skip(2) {
        if !shown.contains(&text) {
            return Err(format!("{text:?} is not among WinUI's texts").into());
        }
    }
    Ok(())
}

fn press_a() -> Outcome<()> {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_A,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: two whole keyboard events.
    match unsafe { SendInput(&keys, size_of::<INPUT>() as i32) } {
        2 => Ok(()),
        _ => Err("Windows took no key".into()),
    }
}

/// Every module of this process by its path. One that is neither Windows'
/// nor from this program's folder would be an installed runtime's.
fn modules() -> Outcome<()> {
    let own = std::env::current_exe()?;
    let own = own.parent().ok_or("no folder")?.to_path_buf();
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or("no SystemRoot")?);
    let mut found = vec![HMODULE::default(); 1024];
    let mut size = 0;
    let bytes = (found.len() * size_of::<HMODULE>()) as u32;
    // SAFETY: the buffer has that many bytes.
    unsafe { EnumProcessModules(GetCurrentProcess(), found.as_mut_ptr(), bytes, &mut size)? };
    found.truncate(size as usize / size_of::<HMODULE>());
    let mut beside = 0;
    for module in found {
        let mut name = [0; MAX_PATH as usize * 4];
        // SAFETY: a module of this process, and a buffer that says its size.
        let length =
            unsafe { GetModuleFileNameExW(Some(GetCurrentProcess()), Some(module), &mut name) };
        let path = PathBuf::from(String::from_utf16_lossy(&name[..length as usize]));
        println!("module {}", path.display());
        // Folder by folder: `C:\app2` is not in `C:\app`.
        let lower = |p: &std::path::Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        if lower(&path).starts_with(lower(&own)) {
            beside += 1;
        } else if !lower(&path).starts_with(lower(&system)) {
            return Err(format!("{} is of another installation", path.display()).into());
        }
    }
    println!("{beside} modules from this program's folder, the others are Windows'");
    // The program, XAML, its controls, the queue and more.
    if beside < 5 {
        return Err("the runtime's modules are not from this program's folder".into());
    }
    Ok(())
}
