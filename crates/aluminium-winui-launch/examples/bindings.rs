//! Writes `src/bindings.rs` from the metadata in the pin's packages, for the
//! names below. After a change here or of the pin:
//! `cargo run -p aluminium-winui-launch --example bindings`.

use aluminium_winui_setup::Setup;

const NAMES: &str = "
Windows.UI.Xaml.Interop.TypeName
Microsoft.UI.Dispatching.DispatcherQueue::{GetForCurrentThread,TryEnqueue}
Microsoft.UI.Xaml.Application::{CreateInstance,Start,Current,Resources}
Microsoft.UI.Xaml.ApplicationInitializationCallback
Microsoft.UI.Xaml.IApplicationOverrides
Microsoft.UI.Xaml.LaunchActivatedEventArgs::{}
Microsoft.UI.Xaml.ResourceDictionary::{MergedDictionaries}
Microsoft.UI.Xaml.Markup.IXamlMetadataProvider
Microsoft.UI.Xaml.Markup.XamlReader::{Load}
Microsoft.UI.Xaml.XamlTypeInfo.XamlControlsXamlMetaDataProvider::{CreateInstance,GetXamlType,GetXamlTypeByFullName,GetXmlnsDefinitions}
Microsoft.UI.Xaml.Controls.XamlControlsResources::{CreateInstance}
Microsoft.UI.Xaml.UIElement::{Focus}
Microsoft.UI.Xaml.FocusState
Microsoft.UI.Xaml.Controls.TextBox::{Text}
Microsoft.UI.Xaml.Window::{CreateInstance,Content,Activate,Close,Title}
";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let setup = Setup::new().accept_microsoft_licence();
    let mut bindgen = windows_bindgen::builder();
    bindgen.input_default();
    for (package, metadata) in [
        ("Microsoft.WindowsAppSDK.Foundation", "metadata"),
        (
            "Microsoft.WindowsAppSDK.InteractiveExperiences",
            "metadata/10.0.18362.0",
        ),
        ("Microsoft.WindowsAppSDK.WinUI", "metadata"),
        (
            "Microsoft.Web.WebView2",
            "lib/Microsoft.Web.WebView2.Core.winmd",
        ),
    ] {
        bindgen.input(setup.package(package)?.join(metadata));
    }
    let output = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bindings.rs");
    for name in NAMES.lines().filter(|l| !l.is_empty()) {
        bindgen.filter(name);
    }
    bindgen
        .composes(["Microsoft.UI.Xaml.Application"])
        .implement("Microsoft.UI.Xaml.IApplicationOverrides")
        .implement("Microsoft.UI.Xaml.Markup.IXamlMetadataProvider")
        .output(output)
        .write();
    println!("{output}");
    Ok(())
}
