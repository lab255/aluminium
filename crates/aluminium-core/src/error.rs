//! Error type shared across Aluminium crates.

use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AluError {
    /// Invalid application setup (no windows, bad configuration).
    #[error("setup error: {0}")]
    Setup(String),
    /// A platform backend failed.
    #[error("backend error: {0}")]
    Backend(String),
    /// The JavaScript/TypeScript runtime failed.
    #[error("script error: {0}")]
    Script(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
