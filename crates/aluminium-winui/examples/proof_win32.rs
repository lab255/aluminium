//! The proof's app on today's Windows backend (or this platform's), to
//! compare with.

#[path = "support/proof_app.rs"]
mod proof_app;

fn main() -> Result<(), aluminium::AluError> {
    aluminium::AppExt::run(proof_app::app())
}
