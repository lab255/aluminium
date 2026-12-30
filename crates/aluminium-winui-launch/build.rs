//! Stages Microsoft's runtime as an app does, when the feature `runtime`
//! asks for it.

fn main() {
    if std::env::var_os("CARGO_FEATURE_RUNTIME").is_some() {
        aluminium_winui_setup::Setup::new()
            .accept_microsoft_licence()
            .manifest("../aluminium-winui-setup/tests/reference/app.manifest")
            .run();
    }
}
