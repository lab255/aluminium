//! The proof's app on WinUI 3.

#[path = "support/proof_app.rs"]
mod proof_app;

fn main() -> Result<(), aluminium::AluError> {
    if std::env::var_os("ALUMINIUM_HEADLESS").is_some() {
        return aluminium::AppExt::run(proof_app::app());
    }
    proof_app::app().run_with(aluminium_winui::WinUiBackend::new())
}
